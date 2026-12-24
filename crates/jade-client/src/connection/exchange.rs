//! What the client owes the host and what the host owes the client, which
//! outlives a connection: requests that wait for an answer, and subscriptions
//! with the last sequence number they saw (D-0041, D-0081).

use super::link::Link;
use crate::SubscriptionError;
use crate::TopicUpdate;
use crate::command::Command;
use crate::command::Failure;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::Message;
use jade_protocol::NoCommonVersion;
use jade_protocol::Notification;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::Response;
use jade_protocol::ResponsePayload;
use jade_protocol::RunIdentifier;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SUBSCRIPTION_CLOSED_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_PART_METHOD;
use jade_protocol::SubscribeParameters;
use jade_protocol::SubscribeResult;
use jade_protocol::SubscriptionClosed;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::SubscriptionUpdatePart;
use jade_protocol::Topic;
use jade_protocol::UNSUBSCRIBE_METHOD;
use jade_protocol::UnsubscribeParameters;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

type Reply = oneshot::Sender<Result<Value, Failure>>;

/// A request that waits for its answer.
struct Pending {
	request: Request,
	reply: Reply,

	/// Whether the client wrote the request to a connection. The host may have
	/// run it then, even though no answer came back. A request that the client
	/// never wrote can go to any run of the host.
	attempted: bool,
}

/// A subscription of the caller.
struct Tracked {
	topic: Topic,
	updates: mpsc::UnboundedSender<Result<TopicUpdate, SubscriptionError>>,

	/// The last sequence number given to the caller, or `None` when the next
	/// subscribe must ask for a snapshot.
	last_sequence: Option<u64>,

	/// The host's number for the subscription on the current connection.
	host: Option<SubscriptionIdentifier>,
}

pub struct Exchange {
	next_identifier: i64,

	/// In the order the caller made them, which is the order of the
	/// identifiers.
	pending: BTreeMap<i64, Pending>,

	subscriptions: BTreeMap<u64, Tracked>,

	/// The `subscribe` requests of the current connection that wait for an
	/// answer, with the subscription each one starts.
	subscribing: HashMap<i64, u64>,

	/// The subscriptions of the current connection, by the host's number.
	routes: HashMap<SubscriptionIdentifier, u64>,

	/// The JSON of the update of each subscription that is arriving in parts, as
	/// far as it came (T-0151).
	parts: HashMap<SubscriptionIdentifier, String>,

	/// The run of the host that answered the last `initialize`.
	last_run: Option<RunIdentifier>,
}

impl Exchange {
	pub fn new() -> Self {
		return Self {
			next_identifier: 1,
			pending: BTreeMap::new(),
			subscriptions: BTreeMap::new(),
			subscribing: HashMap::new(),
			routes: HashMap::new(),
			parts: HashMap::new(),
			last_run: None,
		};
	}

	/// Takes a command of a handle. With a `link`, the command goes to the host
	/// now. Without, it waits for the next connection.
	pub fn accept(&mut self, command: Command, link: Option<&Link>) {
		match command {
			Command::Request { method, parameters, key, reply } => {
				let identifier = self.next_identifier();
				let mut request = Request::new(RequestIdentifier::Number(identifier), method, Some(parameters));

				if let Some(key) = key {
					request = request.with_idempotency_key(key);
				}

				if let Some(link) = link {
					link.send(&request);
				}

				self.pending
					.insert(identifier, Pending { request, reply, attempted: link.is_some() });
			}
			Command::Subscribe { local, topic, last_sequence, updates } => {
				self.subscriptions
					.insert(local, Tracked { topic, updates, last_sequence, host: None });

				if let Some(link) = link {
					self.send_subscribe(local, link);
				}
			}
			Command::Acknowledge { local, sequence } => {
				if let Some(tracked) = self.subscriptions.get_mut(&local) {
					tracked.last_sequence = tracked.last_sequence.max(Some(sequence));
				}
			}
			Command::Unsubscribe { local } => self.unsubscribe(local, link),
		}
	}

	/// Picks up where the last connection stopped, on a new connection to the
	/// run `run` of the host (D-0081).
	pub fn resume(&mut self, run: RunIdentifier, link: &Link) {
		let restarted = self.last_run.as_ref().is_some_and(|last| *last != run);
		self.last_run = Some(run);

		if restarted {
			self.forget_the_old_run();
		}

		let locals: Vec<u64> = self.subscriptions.keys().copied().collect();

		for local in locals {
			self.send_subscribe(local, link);
		}

		// A caller that gave up has dropped its future, and the request has no
		// reader.
		self.pending.retain(|_, pending| return !pending.reply.is_closed());

		for pending in self.pending.values_mut() {
			pending.attempted = true;
			link.send(&pending.request);
		}
	}

	/// Forgets what belonged to the connection that ended. Subscriptions and
	/// requests stay, and the next connection starts them again.
	pub fn lose(&mut self) {
		self.subscribing.clear();
		self.routes.clear();
		self.parts.clear();

		for tracked in self.subscriptions.values_mut() {
			tracked.host = None;
		}
	}

	/// Reads what the host sent.
	pub fn handle(&mut self, frame: Frame, link: &Link) {
		let Frame::Text(text) = frame else {
			return;
		};

		match Message::parse(&text) {
			Ok(Message::Response(response)) => self.answer(response, link),
			Ok(Message::Notification(notification)) => self.notify(notification, link),
			Ok(Message::Request(_)) | Err(_) => {}
		}
	}

	/// Ends every request and subscription, because no version is common to
	/// the client and the host.
	pub fn fail_all(&mut self, error: NoCommonVersion) {
		self.subscribing.clear();
		self.routes.clear();
		self.parts.clear();

		for pending in std::mem::take(&mut self.pending).into_values() {
			reply_with(pending.reply, Err(Failure::VersionNotSupported(error)));
		}

		for tracked in std::mem::take(&mut self.subscriptions).into_values() {
			end_with(&tracked.updates, SubscriptionError::VersionNotSupported(error));
		}
	}

	/// Answers a command with the version error, for a client that stopped
	/// trying.
	pub fn refuse(command: Command, error: NoCommonVersion) {
		match command {
			Command::Request { reply, .. } => reply_with(reply, Err(Failure::VersionNotSupported(error))),
			Command::Subscribe { updates, .. } => end_with(&updates, SubscriptionError::VersionNotSupported(error)),
			Command::Acknowledge { .. } | Command::Unsubscribe { .. } => {}
		}
	}

	/// A request that carries a key and went unanswered may have run on the
	/// host that is gone. The new host forgot the key, so sending the request
	/// again could run it twice, and the caller decides instead (D-0081). A
	/// request without a key changes nothing, and goes again.
	fn forget_the_old_run(&mut self) {
		for tracked in self.subscriptions.values_mut() {
			tracked.last_sequence = None;
		}

		let unsafe_to_repeat: Vec<i64> = self
			.pending
			.iter()
			.filter(|(_, pending)| return pending.attempted && pending.request.idempotency_key.is_some())
			.map(|(identifier, _)| return *identifier)
			.collect();

		for identifier in unsafe_to_repeat {
			if let Some(pending) = self.pending.remove(&identifier) {
				reply_with(pending.reply, Err(Failure::HostRestarted));
			}
		}
	}

	const fn next_identifier(&mut self) -> i64 {
		let identifier = self.next_identifier;
		self.next_identifier += 1;

		return identifier;
	}

	fn send_subscribe(&mut self, local: u64, link: &Link) {
		let Some(tracked) = self.subscriptions.get(&local) else {
			return;
		};

		let parameters = SubscribeParameters { topic: tracked.topic.to_string(), last_sequence: tracked.last_sequence };
		let identifier = self.next_identifier();

		self.subscribing.insert(identifier, local);
		link.send(&Request::new(
			RequestIdentifier::Number(identifier),
			SUBSCRIBE_METHOD,
			serde_json::to_value(parameters).ok(),
		));
	}

	fn send_unsubscribe(&mut self, host: SubscriptionIdentifier, link: &Link) {
		let identifier = self.next_identifier();

		// Nothing waits for the answer.
		link.send(&Request::new(
			RequestIdentifier::Number(identifier),
			UNSUBSCRIBE_METHOD,
			serde_json::to_value(UnsubscribeParameters { subscription: host }).ok(),
		));
	}

	fn unsubscribe(&mut self, local: u64, link: Option<&Link>) {
		let Some(tracked) = self.subscriptions.remove(&local) else {
			return;
		};

		let Some(host) = tracked.host else {
			return;
		};

		self.forget_route(host);

		if let Some(link) = link {
			self.send_unsubscribe(host, link);
		}
	}

	/// Forgets the host's number for a subscription, with the parts of an update
	/// that did not all arrive. Returns the subscription.
	fn forget_route(&mut self, host: SubscriptionIdentifier) -> Option<u64> {
		self.parts.remove(&host);

		return self.routes.remove(&host);
	}

	/// Ends a subscription with a reason, as when the host refuses it.
	fn end(&mut self, local: u64, reason: SubscriptionError) {
		let Some(tracked) = self.subscriptions.remove(&local) else {
			return;
		};

		if let Some(host) = tracked.host {
			self.forget_route(host);
		}

		end_with(&tracked.updates, reason);
	}

	fn answer(&mut self, response: Response, link: &Link) {
		let Some(RequestIdentifier::Number(identifier)) = response.identifier else {
			return;
		};

		if let Some(local) = self.subscribing.remove(&identifier) {
			self.answer_subscribe(local, response.payload, link);

			return;
		}

		// An answer to anything else, as to `unsubscribe`, needs no action.
		if let Some(pending) = self.pending.remove(&identifier) {
			let outcome = match response.payload {
				ResponsePayload::Success { result } => Ok(result),
				ResponsePayload::Failure { error } => Err(Failure::Host(error)),
			};

			reply_with(pending.reply, outcome);
		}
	}

	fn answer_subscribe(&mut self, local: u64, payload: ResponsePayload, link: &Link) {
		match payload {
			ResponsePayload::Success { result } => {
				let Ok(started) = serde_json::from_value::<SubscribeResult>(result) else {
					let error =
						ErrorObject::new(error_code::INTERNAL_ERROR, "the result of subscribe has an unexpected shape");
					self.end(local, SubscriptionError::Rejected(error));

					return;
				};

				match self.subscriptions.get_mut(&local) {
					Some(tracked) => {
						tracked.host = Some(started.subscription);
						self.routes.insert(started.subscription, local);
					}
					// The caller dropped the subscription while the host answered.
					None => self.send_unsubscribe(started.subscription, link),
				}
			}
			ResponsePayload::Failure { error } => match self.subscriptions.get_mut(&local) {
				// The host does not keep the updates after the sequence number, or
				// lost them in a restart. A subscription without one gets a snapshot.
				Some(tracked)
					if error.code == error_code::RESYNCHRONIZATION_REQUIRED && tracked.last_sequence.is_some() =>
				{
					tracked.last_sequence = None;
					self.send_subscribe(local, link);
				}
				Some(_) => self.end(local, SubscriptionError::Rejected(error)),
				None => {}
			},
		}
	}

	fn notify(&mut self, notification: Notification, link: &Link) {
		let Some(parameters) = notification.parameters else {
			return;
		};

		match notification.method.as_str() {
			SUBSCRIPTION_UPDATE_METHOD => self.receive(parameters, link),
			SUBSCRIPTION_UPDATE_PART_METHOD => self.receive_part(parameters, link),
			SUBSCRIPTION_CLOSED_METHOD => self.reopen(parameters, link),
			_ => {}
		}
	}

	/// Takes an update that came in one message.
	fn receive(&mut self, parameters: Value, link: &Link) {
		let Ok(update) = serde_json::from_value::<SubscriptionUpdate<Value>>(parameters) else {
			return;
		};

		self.deliver(update.subscription, update.sequence, || return serde_json::from_value(update.payload), link);
	}

	/// Takes a part of an update, and hands the update over with its last part.
	/// The parts of an update come in order, and only one update of a
	/// subscription arrives at a time.
	fn receive_part(&mut self, parameters: Value, link: &Link) {
		let Ok(part) = serde_json::from_value::<SubscriptionUpdatePart>(parameters) else {
			return;
		};

		// The parts of a subscription that the caller dropped can still arrive.
		if !self.routes.contains_key(&part.subscription) {
			return;
		}

		self.parts.entry(part.subscription).or_default().push_str(&part.text);

		if !part.last {
			return;
		}

		let text = self.parts.remove(&part.subscription).unwrap_or_default();

		self.deliver(part.subscription, part.sequence, || return serde_json::from_str(&text), link);
	}

	/// Hands an update to the caller of its subscription. `decode` runs only
	/// when the caller needs the update.
	fn deliver(
		&mut self,
		subscription: SubscriptionIdentifier,
		sequence: u64,
		decode: impl FnOnce() -> Result<Update, serde_json::Error>,
		link: &Link,
	) {
		let Some(&local) = self.routes.get(&subscription) else {
			return;
		};

		let Some(tracked) = self.subscriptions.get_mut(&local) else {
			return;
		};

		// The host sends each update once, so this guards against a host that
		// repeats one.
		if tracked.last_sequence.is_some_and(|last| sequence <= last) {
			return;
		}

		tracked.last_sequence = Some(sequence);

		let Ok(payload) = decode() else {
			return;
		};

		let topic_update = TopicUpdate { topic: tracked.topic.clone(), sequence, payload };

		if tracked.updates.send(Ok(topic_update)).is_err() {
			self.unsubscribe(local, Some(link));
		}
	}

	/// The host closed a subscription because it cannot send the next update, as
	/// when the client fell behind. The client subscribes again without a
	/// sequence number, and takes the snapshot (D-0083). When the host cannot
	/// send that either, it refuses the subscription, which then ends.
	fn reopen(&mut self, parameters: Value, link: &Link) {
		let Ok(closed) = serde_json::from_value::<SubscriptionClosed>(parameters) else {
			return;
		};

		let Some(local) = self.forget_route(closed.subscription) else {
			return;
		};

		if let Some(tracked) = self.subscriptions.get_mut(&local) {
			tracked.host = None;
			tracked.last_sequence = None;
		}

		self.send_subscribe(local, link);
	}
}

/// Gives a request its outcome. A caller that dropped its future has no
/// reader, and the outcome goes nowhere.
fn reply_with(reply: Reply, outcome: Result<Value, Failure>) {
	let _ = reply.send(outcome);
}

/// Tells the caller of a subscription why it ended. A caller that dropped its
/// subscription has no reader.
fn end_with(updates: &mpsc::UnboundedSender<Result<TopicUpdate, SubscriptionError>>, reason: SubscriptionError) {
	let _ = updates.send(Err(reason));
}
