use super::caller::Caller;
use super::outgoing;
use super::outgoing::Outgoing;
use super::outgoing::QueuedFrame;
use super::outgoing::TooLong;
use super::router::MethodKind;
use super::router::run_handler;
use super::server::Shared;
use super::topic::EndReason;
use super::topic::StartFailure;
use super::topic::Subscription;
use super::topic::Update;
use super::transport::FrameReader;
use super::transport::FrameWriter;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::FrameError;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::InitializeResult;
use jade_protocol::Message;
use jade_protocol::NoCommonVersion;
use jade_protocol::Request;
use jade_protocol::Response;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SubscribeParameters;
use jade_protocol::SubscribeResult;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::UNSUBSCRIBE_METHOD;
use jade_protocol::UnsubscribeParameters;
use jade_protocol::error_code;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::task::JoinSet;

/// Serves one client until it disconnects, or until the host closes the
/// connection after a failed `initialize`.
pub(super) async fn run<R, W>(mut reader: R, writer: W, shared: Arc<Shared>)
where
	R: FrameReader,
	W: FrameWriter + 'static,
{
	let (outgoing, receiver) = outgoing::queue();
	let writer_task = tokio::spawn(write_frames(writer, receiver));

	let mut connection = Connection {
		shared,
		outgoing,
		initialized: false,
		caller: Caller::default(),
		next_subscription: 1,
		subscriptions: HashMap::new(),
		tasks: JoinSet::new(),
	};

	loop {
		match reader.read_frame().await {
			Ok(Some(frame)) => {
				if connection.handle_frame(frame).await == Flow::Close {
					break;
				}
			}
			// The stream is at an end, or out of step.
			Ok(None) | Err(FrameError::Io(_)) => break,
			// The answer names the request, so the client does not wait for another one or send it again.
			Err(FrameError::TooLong { length, request, .. }) => {
				let failure = ErrorObject::message_too_long(length);
				connection.outgoing.answer(Response::failure(request, failure)).await;
			}
			Err(error) => {
				let failure = ErrorObject::new(error_code::INVALID_REQUEST, error.to_string());
				connection.outgoing.answer(Response::failure(None, failure)).await;
			}
		}

		while connection.tasks.try_join_next().is_some() {}
	}

	// Stops the tasks of this connection, so that the writer sees the last
	// sender go, writes what is queued, and closes.
	let Connection { outgoing, tasks, .. } = connection;
	drop(tasks);
	drop(outgoing);
	let _ = writer_task.await;
}

async fn write_frames<W>(mut writer: W, mut receiver: mpsc::Receiver<QueuedFrame>)
where
	W: FrameWriter,
{
	while let Some(queued) = receiver.recv().await {
		if writer.write_frame(&queued.frame).await.is_err() {
			break;
		}
	}

	let _ = writer.close().await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
	Continue,
	Close,
}

struct Connection {
	shared: Arc<Shared>,
	outgoing: Outgoing,
	initialized: bool,

	/// Who the client said it is in `initialize`. Every method it calls gets
	/// it.
	caller: Caller,

	next_subscription: u64,
	subscriptions: HashMap<SubscriptionIdentifier, AbortHandle>,

	/// The tasks of requests and subscriptions. They end with the connection.
	tasks: JoinSet<()>,
}

impl Connection {
	async fn handle_frame(&mut self, frame: Frame) -> Flow {
		let text = match frame {
			Frame::Text(text) => text,
			Frame::Binary(_) => {
				// No stream exists before M-0002 (D-0053), so no binary frame
				// has a meaning. The connection stays open.
				let failure =
					ErrorObject::new(error_code::BINARY_FRAMES_UNSUPPORTED, "this host does not support binary frames");

				self.outgoing.answer(Response::failure(None, failure)).await;

				return Flow::Continue;
			}
		};

		return match Message::parse(&text) {
			Ok(Message::Request(request)) => self.handle_request(request).await,
			// The host sends no requests yet, and a notification gets no answer.
			Ok(Message::Notification(_) | Message::Response(_)) => Flow::Continue,
			Err(failure) => {
				self.outgoing.answer(Response::failure(None, failure)).await;

				Flow::Continue
			}
		};
	}

	async fn handle_request(&mut self, request: Request) -> Flow {
		if request.method == INITIALIZE_METHOD {
			return self.initialize(request).await;
		}

		if !self.initialized {
			let failure = ErrorObject::new(error_code::NOT_INITIALIZED, "the first request must be initialize");
			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return Flow::Continue;
		}

		match request.method.as_str() {
			SUBSCRIBE_METHOD => self.subscribe(request).await,
			UNSUBSCRIBE_METHOD => self.unsubscribe(request).await,
			_ => self.call(request).await,
		}

		return Flow::Continue;
	}

	async fn initialize(&mut self, request: Request) -> Flow {
		if self.initialized {
			let failure = ErrorObject::new(error_code::INVALID_REQUEST, "the connection is already initialized");
			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return Flow::Continue;
		}

		let parameters: InitializeParameters = match parse_parameters(request.parameters) {
			Ok(parameters) => parameters,
			Err(failure) => {
				self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

				return Flow::Continue;
			}
		};

		let host = self.shared.versions;
		let Some(version) = host.highest_common(&parameters.versions) else {
			let data = NoCommonVersion { client: parameters.versions, host };
			let failure = ErrorObject::new(
				error_code::NO_COMMON_VERSION,
				"the client and the host support no protocol version in common",
			)
			.with_data(serde_json::to_value(data).unwrap_or(Value::Null));

			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return Flow::Close;
		};

		self.initialized = true;
		self.caller = Caller::from(parameters.client);

		if parameters.capabilities.update_parts {
			self.outgoing.take_parts();
		}

		let result = InitializeResult { version, capabilities: self.shared.capabilities, run: self.shared.run.clone() };

		self.send_result(request.identifier, &result).await;

		return Flow::Continue;
	}

	async fn subscribe(&mut self, request: Request) {
		let parameters: SubscribeParameters = match parse_parameters(request.parameters) {
			Ok(parameters) => parameters,
			Err(failure) => {
				self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

				return;
			}
		};

		let Some(topic) = self.shared.router.find_topic(&parameters.topic) else {
			let failure =
				ErrorObject::new(error_code::UNKNOWN_TOPIC, format!("there is no topic {}", parameters.topic));

			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return;
		};

		let (subscription, latest_sequence) = match topic.subscribe(parameters.last_sequence) {
			Ok(started) => started,
			Err(reason) => {
				let failure = start_failure(reason);
				self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

				return;
			}
		};

		if let Some(failure) = subscription
			.snapshot()
			.and_then(|snapshot| return self.outgoing.refuse(snapshot))
		{
			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return;
		}

		let identifier = SubscriptionIdentifier(self.next_subscription);
		self.next_subscription += 1;

		// The response goes into the queue before the task that sends updates
		// starts, so the client knows the subscription before its first update.
		let result = SubscribeResult { subscription: identifier, latest_sequence };
		self.send_result(request.identifier, &result).await;

		let handle = self
			.tasks
			.spawn(forward_updates(subscription, identifier, self.outgoing.clone()));
		self.subscriptions.insert(identifier, handle);
	}

	async fn unsubscribe(&mut self, request: Request) {
		let parameters: UnsubscribeParameters = match parse_parameters(request.parameters) {
			Ok(parameters) => parameters,
			Err(failure) => {
				self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

				return;
			}
		};

		let Some(handle) = self.subscriptions.remove(&parameters.subscription) else {
			let failure = ErrorObject::new(error_code::INVALID_PARAMS, "the connection has no such subscription");
			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return;
		};

		handle.abort();
		self.outgoing.answer(Response::success(request.identifier, Value::Null)).await;
	}

	/// Calls a method of the router, and answers when it finishes. Requests
	/// run side by side, so a slow one does not hold up the rest, and the
	/// responses come in the order they finish.
	async fn call(&mut self, request: Request) {
		let Some(method) = self.shared.router.find_method(&request.method) else {
			let failure =
				ErrorObject::new(error_code::METHOD_NOT_FOUND, format!("there is no method {}", request.method));

			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return;
		};

		let handler = Arc::clone(&method.handler);
		let outgoing = self.outgoing.clone();
		let caller = self.caller.clone();

		if method.kind == MethodKind::Query {
			self.tasks.spawn(async move {
				let outcome = run_handler(&handler, caller, request.parameters).await;
				outgoing.answer(Response::from_outcome(request.identifier, outcome)).await;
			});

			return;
		}

		let Some(key) = request.idempotency_key else {
			let failure = ErrorObject::new(
				error_code::INVALID_REQUEST,
				format!("{} changes state, so the request needs an idempotencyKey", request.method),
			);

			self.outgoing.answer(Response::failure(Some(request.identifier), failure)).await;

			return;
		};

		let shared = Arc::clone(&self.shared);
		self.tasks.spawn(async move {
			let outcome = shared
				.idempotency
				.run(key, &request.method, request.parameters, caller, handler)
				.await;

			outgoing.answer(Response::from_outcome(request.identifier, outcome)).await;
		});
	}

	async fn send_result<T>(&self, identifier: jade_protocol::RequestIdentifier, result: &T)
	where
		T: Serialize + Sync,
	{
		let response = match serde_json::to_value(result) {
			Ok(result) => Response::success(identifier, result),
			Err(_) => Response::failure(Some(identifier), unwritable()),
		};

		self.outgoing.answer(response).await;
	}
}

/// Sends the updates of one subscription, in order, until the client leaves,
/// the topic is gone, or the host closes the subscription. It closes one whose
/// client falls too far behind, or cannot take an update because of its
/// length. The client then subscribes again, and what it gets is a snapshot
/// or an error.
pub(super) async fn forward_updates(
	mut subscription: Subscription,
	identifier: SubscriptionIdentifier,
	outgoing: Outgoing,
) {
	loop {
		match subscription.next().await {
			Ok(updates) => {
				for Update { sequence, payload } in updates {
					let sent = outgoing.update(identifier, sequence, &payload).await;

					if sent == Err(TooLong) {
						outgoing.closed(identifier).await;

						return;
					}
				}
			}
			Err(EndReason::Behind) => {
				outgoing.closed(identifier).await;

				return;
			}
			Err(EndReason::Dropped) => return,
		}
	}
}

fn parse_parameters<T>(parameters: Option<Value>) -> Result<T, ErrorObject>
where
	T: DeserializeOwned,
{
	let invalid = |message: String| return ErrorObject::new(error_code::INVALID_PARAMS, message);

	let parameters = parameters.ok_or_else(|| invalid("the method needs parameters".to_owned()))?;

	return serde_json::from_value(parameters).map_err(|error| invalid(error.to_string()));
}

fn start_failure(reason: StartFailure) -> ErrorObject {
	return match reason {
		StartFailure::BehindRetention { oldest } => ErrorObject::new(
			error_code::RESYNCHRONIZATION_REQUIRED,
			"the host no longer keeps the updates after that sequence number",
		)
		.with_data(serde_json::json!({ "oldestSequence": oldest })),
		StartFailure::AheadOfTopic { latest } => {
			ErrorObject::new(error_code::RESYNCHRONIZATION_REQUIRED, "that sequence number is ahead of the topic")
				.with_data(serde_json::json!({ "latestSequence": latest }))
		}
		StartFailure::Dropped => ErrorObject::new(error_code::UNKNOWN_TOPIC, "the topic no longer exists"),
	};
}

fn unwritable() -> ErrorObject {
	return ErrorObject::new(error_code::INTERNAL_ERROR, "the host could not write the result");
}
