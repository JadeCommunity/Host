use super::Caller;
use super::DEFAULT_RETENTION;
use super::LaterRouter;
use super::Router;
use super::Server;
use super::SocketError;
use super::Topic;
use super::UnixSocketListener;
use super::add_method_with_caller;
use super::connection::forward_updates;
use super::idempotency::IdempotencyStore;
use super::outgoing::queue;
use super::topic::Snapshot;
use crate::state::StateDirectory;
use jade_protocol::Capabilities;
use jade_protocol::ClientInformation;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::InitializeResult;
use jade_protocol::MAXIMUM_PAYLOAD_LENGTH;
use jade_protocol::Message;
use jade_protocol::NoCommonVersion;
use jade_protocol::ProtocolVersion;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::Response;
use jade_protocol::ResponsePayload;
use jade_protocol::RunIdentifier;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SUBSCRIPTION_CLOSED_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_PART_METHOD;
use jade_protocol::SubscribeError;
use jade_protocol::SubscribeParameters;
use jade_protocol::SubscribeResult;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::SubscriptionUpdatePart;
use jade_protocol::UNSUBSCRIBE_METHOD;
use jade_protocol::UnsubscribeParameters;
use jade_protocol::VersionRange;
use jade_protocol::error_code;
use jade_protocol::method::Empty;
use jade_protocol::method::Method;
use jade_protocol::method::MethodError;
use jade_protocol::method::NoError;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json;
use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tokio::time::timeout;

type TestResult = Result<(), Box<dyn Error>>;

/// Nothing in these tests takes this long, and a test that waits on a socket
/// must not hang the whole run.
const PATIENCE: Duration = Duration::from_secs(5);

const HOST_RANGE: VersionRange = jade_protocol::SUPPORTED_VERSIONS;

/// A running host. The socket path stays under the 104 bytes of macOS.
struct Host {
	_directory: TempDir,
	state: StateDirectory,
	run: RunIdentifier,
	task: JoinHandle<()>,
}

impl Host {
	fn start(router: Router) -> Result<Self, Box<dyn Error>> {
		let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
		let state = StateDirectory::open(directory.path().join("s"))?;

		let listener = UnixSocketListener::bind_in(&state)?;
		let server = Server::new(router);
		let run = server.run().clone();
		let task = tokio::spawn(async move {
			let _ = server.serve(listener).await;
		});

		return Ok(Self { _directory: directory, state, run, task });
	}

	fn path(&self) -> PathBuf {
		return UnixSocketListener::path_in(&self.state);
	}

	async fn connect(&self) -> Result<Client, Box<dyn Error>> {
		let stream = timeout(PATIENCE, UnixStream::connect(self.path())).await??;
		let (reader, writer) = stream.into_split();

		return Ok(Client { reader, writer, next_identifier: 1 });
	}

	async fn connect_initialized(&self) -> Result<Client, Box<dyn Error>> {
		let mut client = self.connect().await?;
		client.initialize(HOST_RANGE).await?;

		return Ok(client);
	}
}

impl Drop for Host {
	fn drop(&mut self) {
		self.task.abort();
	}
}

struct Client {
	reader: OwnedReadHalf,
	writer: OwnedWriteHalf,
	next_identifier: i64,
}

impl Client {
	async fn send<T>(&mut self, message: &T) -> TestResult
	where
		T: Serialize + Sync,
	{
		write_frame(&mut self.writer, &Frame::from_json(message)?).await?;

		return Ok(());
	}

	async fn send_frame(&mut self, frame: &Frame) -> TestResult {
		write_frame(&mut self.writer, frame).await?;

		return Ok(());
	}

	/// The next message of the host, or `None` when it closed the connection.
	async fn receive(&mut self) -> Result<Option<Message>, Box<dyn Error>> {
		return match timeout(PATIENCE, read_frame(&mut self.reader)).await?? {
			Some(Frame::Text(text)) => Ok(Some(Message::parse(&text)?)),
			Some(Frame::Binary(_)) => Err("the host sent a binary frame".into()),
			None => Ok(None),
		};
	}

	async fn receive_response(&mut self) -> Result<Response, Box<dyn Error>> {
		return match self.receive().await? {
			Some(Message::Response(response)) => Ok(response),
			other => Err(format!("expected a response, got {other:?}").into()),
		};
	}

	/// The next part of an update of a subscription.
	async fn receive_part(&mut self) -> Result<SubscriptionUpdatePart, Box<dyn Error>> {
		return match self.receive().await? {
			Some(Message::Notification(notification)) if notification.method == SUBSCRIPTION_UPDATE_PART_METHOD => {
				Ok(serde_json::from_value(notification.parameters.ok_or("no parameters")?)?)
			}

			_ => Err("expected a part of an update".into()),
		};
	}

	/// The next update of a subscription.
	async fn receive_update(&mut self) -> Result<SubscriptionUpdate<Value>, Box<dyn Error>> {
		return match self.receive().await? {
			Some(Message::Notification(notification)) if notification.method == SUBSCRIPTION_UPDATE_METHOD => {
				Ok(serde_json::from_value(notification.parameters.ok_or("no parameters")?)?)
			}

			other => Err(format!("expected an update, got {other:?}").into()),
		};
	}

	async fn call(
		&mut self,
		method: &str,
		parameters: Option<Value>,
		key: Option<&str>,
	) -> Result<Response, Box<dyn Error>> {
		let identifier = RequestIdentifier::Number(self.next_identifier);
		self.next_identifier += 1;

		let mut request = Request::new(identifier, method, parameters);

		if let Some(key) = key {
			request = request.with_idempotency_key(key);
		}

		self.send(&request).await?;

		return self.receive_response().await;
	}

	async fn initialize(&mut self, versions: VersionRange) -> Result<Response, Box<dyn Error>> {
		return self
			.initialize_with(versions, Capabilities { streams: true, update_parts: false })
			.await;
	}

	async fn initialize_with(
		&mut self,
		versions: VersionRange,
		capabilities: Capabilities,
	) -> Result<Response, Box<dyn Error>> {
		let parameters = InitializeParameters { versions, capabilities, client: None };

		return self
			.call(INITIALIZE_METHOD, Some(serde_json::to_value(parameters)?), None)
			.await;
	}

	async fn subscribe(&mut self, topic: &str, last_sequence: Option<u64>) -> Result<Response, Box<dyn Error>> {
		let parameters = SubscribeParameters { topic: topic.to_owned(), last_sequence };

		return self.call(SUBSCRIBE_METHOD, Some(serde_json::to_value(parameters)?), None).await;
	}
}

fn success<T>(response: Response) -> Result<T, Box<dyn Error>>
where
	T: DeserializeOwned,
{
	return match response.payload {
		ResponsePayload::Success { result } => Ok(serde_json::from_value(result)?),
		ResponsePayload::Failure { error } => Err(format!("the request failed: {error}").into()),
	};
}

fn failure(response: Response) -> Result<ErrorObject, Box<dyn Error>> {
	return match response.payload {
		ResponsePayload::Failure { error } => Ok(error),
		ResponsePayload::Success { result } => Err(format!("the request succeeded: {result}").into()),
	};
}

/// A router with a topic named `events`, a query, and commands that count how
/// often they run.
fn router(topic: &Topic, runs: &Arc<AtomicUsize>) -> Router {
	let counted = Arc::clone(runs);
	let slow = Arc::clone(runs);

	return Router::new()
		.topic("events", topic.clone())
		.query("echo", |parameters| async move { Ok(parameters.unwrap_or(Value::Null)) })
		.query("explode", |_| async move { panic!("a test handler that fails") })
		.command("count", move |_| {
			let runs = Arc::clone(&counted);

			return async move { Ok(json!({ "run": runs.fetch_add(1, Ordering::SeqCst) + 1 })) };
		})
		.command("slow", move |_| {
			let runs = Arc::clone(&slow);

			return async move {
				sleep(Duration::from_millis(200)).await;

				Ok(json!({ "run": runs.fetch_add(1, Ordering::SeqCst) + 1 }))
			};
		});
}

fn start() -> Result<(Host, Topic, Arc<AtomicUsize>), Box<dyn Error>> {
	let topic = Topic::with_retention(DEFAULT_RETENTION);
	let runs = Arc::new(AtomicUsize::new(0));
	let host = Host::start(router(&topic, &runs))?;

	return Ok((host, topic, runs));
}

#[tokio::test]
async fn socket_agrees_on_a_version_and_answers_with_its_capabilities() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect().await?;

	let response = client
		.initialize(VersionRange { minimum: ProtocolVersion(0), maximum: ProtocolVersion(7) })
		.await?;

	let result: InitializeResult = success(response)?;
	assert_eq!(result.version, HOST_RANGE.maximum);
	assert_eq!(result.capabilities, Capabilities { streams: false, update_parts: true });

	return Ok(());
}

#[tokio::test]
async fn socket_names_the_run_of_the_host_in_every_initialize() -> TestResult {
	let (host, _, _) = start()?;
	let (other, _, _) = start()?;

	let mut first = host.connect().await?;
	let mut second = host.connect().await?;
	let mut elsewhere = other.connect().await?;

	let first: InitializeResult = success(first.initialize(HOST_RANGE).await?)?;
	let second: InitializeResult = success(second.initialize(HOST_RANGE).await?)?;
	let elsewhere: InitializeResult = success(elsewhere.initialize(HOST_RANGE).await?)?;

	assert_eq!(first.run, host.run);
	assert_eq!(second.run, host.run);
	assert_ne!(elsewhere.run, host.run, "a host that starts again makes a new identifier");
	assert_ne!(host.run.as_str(), "");

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_client_without_a_common_version_and_closes() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect().await?;
	let range = VersionRange { minimum: ProtocolVersion(3), maximum: ProtocolVersion(5) };

	let response = client.initialize(range).await?;

	let error = failure(response)?;
	assert_eq!(error.code, error_code::NO_COMMON_VERSION);
	let ranges: NoCommonVersion = serde_json::from_value(error.data.ok_or("no data")?)?;
	assert_eq!(ranges, NoCommonVersion { client: range, host: HOST_RANGE });
	assert!(client.receive().await?.is_none(), "the host keeps the connection open");

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_requests_before_initialize() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect().await?;

	let response = client.call("echo", Some(json!(1)), None).await?;

	assert_eq!(failure(response)?.code, error_code::NOT_INITIALIZED);

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_second_initialize() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.initialize(HOST_RANGE).await?;

	assert_eq!(failure(response)?.code, error_code::INVALID_REQUEST);

	return Ok(());
}

#[tokio::test]
async fn socket_streams_updates_in_order_with_increasing_sequence_numbers() -> TestResult {
	let (host, topic, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let result: SubscribeResult = success(client.subscribe("events", None).await?)?;

	for number in 1..=3 {
		topic.publish(json!({ "number": number }));
	}

	for number in 1..=3_u64 {
		let update = client.receive_update().await?;

		assert_eq!(update.subscription, result.subscription);
		assert_eq!(update.sequence, number);
		assert_eq!(update.payload, json!({ "number": number }));
	}

	return Ok(());
}

#[tokio::test]
async fn socket_sends_updates_to_every_subscriber() -> TestResult {
	let (host, topic, _) = start()?;
	let mut first = host.connect_initialized().await?;
	let mut second = host.connect_initialized().await?;
	success::<SubscribeResult>(first.subscribe("events", None).await?)?;
	success::<SubscribeResult>(second.subscribe("events", None).await?)?;

	topic.publish(json!("shared"));

	assert_eq!(first.receive_update().await?.sequence, 1);
	assert_eq!(second.receive_update().await?.sequence, 1);

	return Ok(());
}

#[tokio::test]
async fn socket_sends_a_subscriber_only_the_updates_after_it_subscribed() -> TestResult {
	let (host, topic, _) = start()?;
	topic.publish(json!("old"));
	let mut client = host.connect_initialized().await?;

	let result: SubscribeResult = success(client.subscribe("events", None).await?)?;
	topic.publish(json!("new"));

	assert_eq!(result.latest_sequence, 1);
	assert_eq!(client.receive_update().await?.sequence, 2);

	return Ok(());
}

#[tokio::test]
async fn socket_replays_the_updates_after_the_last_sequence_before_the_live_ones() -> TestResult {
	let (host, topic, _) = start()?;

	for number in 1..=4 {
		topic.publish(json!(number));
	}

	let mut client = host.connect_initialized().await?;

	let result: SubscribeResult = success(client.subscribe("events", Some(2)).await?)?;
	topic.publish(json!(5));

	assert_eq!(result.latest_sequence, 4);

	for number in 3..=5_u64 {
		assert_eq!(client.receive_update().await?.sequence, number);
	}

	return Ok(());
}

#[tokio::test]
async fn socket_sends_no_update_when_the_client_is_up_to_date() -> TestResult {
	let (host, topic, _) = start()?;
	topic.publish(json!(1));
	let mut client = host.connect_initialized().await?;

	success::<SubscribeResult>(client.subscribe("events", Some(1)).await?)?;
	let response = client.call("echo", Some(json!("next")), None).await?;

	assert_eq!(success::<Value>(response)?, json!("next"));

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_subscription_that_needs_updates_the_topic_dropped() -> TestResult {
	let topic = Topic::with_retention(2);
	let host = Host::start(Router::new().topic("events", topic.clone()))?;

	for number in 1..=5 {
		topic.publish(json!(number));
	}

	let mut client = host.connect_initialized().await?;

	let response = client.subscribe("events", Some(1)).await?;

	let error = failure(response)?;
	assert_eq!(error.code, error_code::RESYNCHRONIZATION_REQUIRED);
	assert_eq!(error.data, Some(json!({ "oldestSequence": 4 })));

	let response = client.subscribe("events", Some(3)).await?;
	success::<SubscribeResult>(response)?;
	assert_eq!(client.receive_update().await?.sequence, 4);
	assert_eq!(client.receive_update().await?.sequence, 5);

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_sequence_ahead_of_the_topic() -> TestResult {
	let (host, topic, _) = start()?;
	topic.publish(json!(1));
	let mut client = host.connect_initialized().await?;

	let response = client.subscribe("events", Some(9)).await?;

	let error = failure(response)?;
	assert_eq!(error.code, error_code::RESYNCHRONIZATION_REQUIRED);
	assert_eq!(error.data, Some(json!({ "latestSequence": 1 })));

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_an_unknown_topic() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.subscribe("missing", None).await?;

	assert_eq!(failure(response)?.code, error_code::UNKNOWN_TOPIC);

	return Ok(());
}

#[tokio::test]
async fn socket_stops_sending_updates_after_unsubscribe() -> TestResult {
	let (host, topic, _) = start()?;
	let mut client = host.connect_initialized().await?;
	let result: SubscribeResult = success(client.subscribe("events", None).await?)?;
	let parameters = UnsubscribeParameters { subscription: result.subscription };

	let response = client
		.call(UNSUBSCRIBE_METHOD, Some(serde_json::to_value(parameters)?), None)
		.await?;

	topic.publish(json!("unseen"));
	let echoed = client.call("echo", Some(json!("after")), None).await?;

	assert_eq!(success::<Value>(response)?, Value::Null);
	assert_eq!(success::<Value>(echoed)?, json!("after"));

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_to_unsubscribe_an_unknown_subscription() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;
	let parameters = UnsubscribeParameters { subscription: SubscriptionIdentifier(99) };

	let response = client
		.call(UNSUBSCRIBE_METHOD, Some(serde_json::to_value(parameters)?), None)
		.await?;

	assert_eq!(failure(response)?.code, error_code::INVALID_PARAMS);

	return Ok(());
}

#[tokio::test]
async fn socket_returns_the_first_result_for_a_repeated_key_and_runs_the_request_once() -> TestResult {
	let (host, _, runs) = start()?;
	let mut client = host.connect_initialized().await?;

	let first = client.call("count", Some(json!({ "a": 1 })), Some("K")).await?;
	let second = client.call("count", Some(json!({ "a": 1 })), Some("K")).await?;

	assert_eq!(success::<Value>(first)?, json!({ "run": 1 }));
	assert_eq!(success::<Value>(second)?, json!({ "run": 1 }));
	assert_eq!(runs.load(Ordering::SeqCst), 1);

	return Ok(());
}

#[tokio::test]
async fn socket_runs_a_request_with_another_key_again() -> TestResult {
	let (host, _, runs) = start()?;
	let mut client = host.connect_initialized().await?;

	client.call("count", None, Some("A")).await?;
	let second = client.call("count", None, Some("B")).await?;

	assert_eq!(success::<Value>(second)?, json!({ "run": 2 }));
	assert_eq!(runs.load(Ordering::SeqCst), 2);

	return Ok(());
}

#[tokio::test]
async fn socket_keeps_a_key_across_connections() -> TestResult {
	let (host, _, runs) = start()?;
	let mut first = host.connect_initialized().await?;
	first.call("count", None, Some("K")).await?;
	drop(first);
	let mut second = host.connect_initialized().await?;

	let response = second.call("count", None, Some("K")).await?;

	assert_eq!(success::<Value>(response)?, json!({ "run": 1 }));
	assert_eq!(runs.load(Ordering::SeqCst), 1);

	return Ok(());
}

#[tokio::test]
async fn socket_runs_a_request_once_when_the_same_key_arrives_while_it_runs() -> TestResult {
	let (host, _, runs) = start()?;
	let mut first = host.connect_initialized().await?;
	let mut second = host.connect_initialized().await?;

	let (one, two) = tokio::join!(first.call("slow", None, Some("K")), second.call("slow", None, Some("K")));

	assert_eq!(success::<Value>(one?)?, json!({ "run": 1 }));
	assert_eq!(success::<Value>(two?)?, json!({ "run": 1 }));
	assert_eq!(runs.load(Ordering::SeqCst), 1);

	return Ok(());
}

#[tokio::test]
async fn socket_finishes_a_request_whose_client_left_and_answers_the_retry() -> TestResult {
	let (host, _, runs) = start()?;
	let mut first = host.connect_initialized().await?;
	first
		.send(&Request::new(RequestIdentifier::Number(1), "slow", None).with_idempotency_key("K"))
		.await?;

	drop(first);
	let mut second = host.connect_initialized().await?;

	let response = second.call("slow", None, Some("K")).await?;

	assert_eq!(success::<Value>(response)?, json!({ "run": 1 }));
	assert_eq!(runs.load(Ordering::SeqCst), 1);

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_key_that_another_request_used() -> TestResult {
	let (host, _, runs) = start()?;
	let mut client = host.connect_initialized().await?;
	client.call("count", Some(json!(1)), Some("K")).await?;

	let response = client.call("count", Some(json!(2)), Some("K")).await?;

	assert_eq!(failure(response)?.code, error_code::IDEMPOTENCY_KEY_REUSED);
	assert_eq!(runs.load(Ordering::SeqCst), 1);

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_state_changing_request_without_a_key() -> TestResult {
	let (host, _, runs) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.call("count", None, None).await?;

	assert_eq!(failure(response)?.code, error_code::INVALID_REQUEST);
	assert_eq!(runs.load(Ordering::SeqCst), 0);

	return Ok(());
}

#[tokio::test]
async fn socket_answers_a_binary_frame_with_an_error_and_keeps_the_connection_open() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	client.send_frame(&Frame::Binary(vec![1, 2, 3])).await?;
	let refusal = client.receive_response().await?;
	let echoed = client.call("echo", Some(json!("still here")), None).await?;

	assert_eq!(refusal.identifier, None);
	assert_eq!(failure(refusal)?.code, error_code::BINARY_FRAMES_UNSUPPORTED);
	assert_eq!(success::<Value>(echoed)?, json!("still here"));

	return Ok(());
}

#[tokio::test]
async fn socket_answers_a_binary_frame_before_initialize() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect().await?;

	client.send_frame(&Frame::Binary(vec![0])).await?;

	let response = client.receive_response().await?;
	assert_eq!(failure(response)?.code, error_code::BINARY_FRAMES_UNSUPPORTED);

	return Ok(());
}

#[tokio::test]
async fn socket_answers_an_unknown_frame_kind_and_keeps_the_connection_open() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	client.writer.write_all(&[0, 0, 0, 1, 9, 0]).await?;
	let refusal = client.receive_response().await?;
	let echoed = client.call("echo", Some(json!(1)), None).await?;

	assert_eq!(failure(refusal)?.code, error_code::INVALID_REQUEST);
	assert_eq!(success::<Value>(echoed)?, json!(1));

	return Ok(());
}

#[tokio::test]
async fn socket_answers_a_request_that_does_not_fit_in_a_frame_and_keeps_the_connection_open() -> TestResult {
	let (host, _, runs) = start()?;
	let mut client = host.connect_initialized().await?;
	let identifier = RequestIdentifier::Text("too long".to_owned());
	let parameters = json!("a".repeat(MAXIMUM_PAYLOAD_LENGTH));
	let request = Request::new(identifier.clone(), "count", Some(parameters)).with_idempotency_key("K");
	let text = serde_json::to_string(&request)?;

	// The library refuses to write such a frame, so the test writes it by itself.
	client.writer.write_all(&u32::try_from(text.len())?.to_be_bytes()).await?;
	client.writer.write_all(&[0]).await?;
	client.writer.write_all(text.as_bytes()).await?;

	let refusal = client.receive_response().await?;
	let echoed = client.call("echo", Some(json!("still here")), None).await?;

	assert_eq!(refusal.identifier, Some(identifier));
	assert_eq!(failure(refusal)?, ErrorObject::message_too_long(text.len()));
	assert_eq!(success::<Value>(echoed)?, json!("still here"));
	assert_eq!(runs.load(Ordering::SeqCst), 0);

	return Ok(());
}

#[tokio::test]
async fn socket_answers_text_that_is_not_json_and_keeps_the_connection_open() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	client.send_frame(&Frame::Text("{".to_owned())).await?;
	let refusal = client.receive_response().await?;
	let echoed = client.call("echo", Some(json!(2)), None).await?;

	assert_eq!(failure(refusal)?.code, error_code::PARSE_ERROR);
	assert_eq!(success::<Value>(echoed)?, json!(2));

	return Ok(());
}

#[tokio::test]
async fn socket_answers_a_method_that_does_not_exist() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.call("missing", None, None).await?;

	assert_eq!(failure(response)?.code, error_code::METHOD_NOT_FOUND);

	return Ok(());
}

#[tokio::test]
async fn socket_holds_only_the_requests_for_what_the_host_does_not_serve_yet() -> TestResult {
	let later = LaterRouter::new();
	let (early, late) = (Topic::with_retention(8), Topic::with_retention(8));

	let host = Host::start(
		Router::new()
			.topic("early", early)
			.query("early/list", |_| async { return Ok(json!("early")) })
			.later(later.clone()),
	)?;

	let mut client = host.connect_initialized().await?;

	let request = |identifier, method: &str, parameters| {
		return Request::new(RequestIdentifier::Number(identifier), method, parameters);
	};

	let subscribe = |topic: &str| {
		return serde_json::to_value(SubscribeParameters { topic: topic.to_owned(), last_sequence: None });
	};

	client.send(&request(100, "late/list", None)).await?;
	client.send(&request(101, SUBSCRIBE_METHOD, Some(subscribe("late")?))).await?;
	client.send(&request(102, "nowhere", None)).await?;
	client.send(&request(103, "early/list", None)).await?;
	client.send(&request(104, SUBSCRIBE_METHOD, Some(subscribe("early")?))).await?;

	let mut answered = Vec::new();

	for _ in 0..2 {
		answered.push(client.receive_response().await?.identifier);
	}

	answered.sort_by_key(|identifier| return format!("{identifier:?}"));

	assert_eq!(answered, [103, 104].map(|identifier| return Some(RequestIdentifier::Number(identifier))));

	later.serve(
		Router::new()
			.topic("late", late.clone())
			.query("late/list", |_| async { return Ok(json!("late")) }),
	);

	let mut outcomes = Vec::new();

	for _ in 0..3 {
		let response = client.receive_response().await?;

		outcomes.push((response.identifier, matches!(response.payload, ResponsePayload::Success { .. })));
	}

	outcomes.sort_by_key(|(identifier, _)| return format!("{identifier:?}"));

	assert_eq!(
		outcomes,
		[(100, true), (101, true), (102, false)]
			.map(|(identifier, is_served)| return (Some(RequestIdentifier::Number(identifier)), is_served))
	);

	late.publish(json!("news"));
	assert_eq!(client.receive_update().await?.payload, json!("news"));

	return Ok(());
}

#[tokio::test]
async fn socket_answers_parameters_that_do_not_fit_the_method() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.call(SUBSCRIBE_METHOD, Some(json!({ "topic": 3 })), None).await?;

	assert_eq!(failure(response)?.code, error_code::INVALID_PARAMS);

	return Ok(());
}

#[tokio::test]
async fn socket_answers_an_internal_error_when_a_method_panics() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;

	let response = client.call("explode", None, None).await?;
	let echoed = client.call("echo", Some(json!(3)), None).await?;

	assert_eq!(failure(response)?.code, error_code::INTERNAL_ERROR);
	assert_eq!(success::<Value>(echoed)?, json!(3));

	return Ok(());
}

#[tokio::test]
async fn socket_answers_requests_in_the_order_they_finish() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;
	client
		.send(&Request::new(RequestIdentifier::Number(10), "slow", None).with_idempotency_key("K"))
		.await?;

	client
		.send(&Request::new(RequestIdentifier::Number(11), "echo", Some(json!("fast"))))
		.await?;

	let first = client.receive_response().await?;
	let second = client.receive_response().await?;

	assert_eq!(first.identifier, Some(RequestIdentifier::Number(11)));
	assert_eq!(second.identifier, Some(RequestIdentifier::Number(10)));

	return Ok(());
}

#[tokio::test]
async fn socket_file_can_only_be_opened_by_its_owner() -> TestResult {
	// The operating system refuses another user at the permission check, and
	// this test runs with one user. It checks the mode of the file instead:
	// connecting needs write permission, and only the owner has it.
	let (host, _, _) = start()?;

	let mode = fs::metadata(host.path())?.permissions().mode() & 0o777;

	assert_eq!(mode, 0o600);

	return Ok(());
}

#[tokio::test]
async fn socket_file_is_in_the_state_directory() -> TestResult {
	let (host, _, _) = start()?;

	assert_eq!(host.path().parent(), Some(host.state.path()));
	assert_eq!(fs::metadata(host.state.path())?.permissions().mode() & 0o777, 0o700);
	assert!(host.path().exists());

	return Ok(());
}

#[tokio::test]
async fn socket_file_goes_away_with_the_listener() -> TestResult {
	let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
	let path = directory.path().join("host.sock");

	let listener = UnixSocketListener::bind(&path)?;
	assert!(path.exists());
	drop(listener);

	assert!(!path.exists());

	return Ok(());
}

#[tokio::test]
async fn socket_path_that_is_too_long_is_reported() -> TestResult {
	let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
	let path = directory.path().join("x".repeat(120)).join("host.sock");

	let error = UnixSocketListener::bind(&path).expect_err("the path is too long");

	assert!(matches!(&error, SocketError::PathTooLong { length, maximum, .. } if length > maximum));
	assert!(error.to_string().contains("shorter"), "{error}");

	return Ok(());
}

#[tokio::test]
async fn socket_replaces_a_file_that_a_crashed_host_left() -> TestResult {
	let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
	let path = directory.path().join("host.sock");

	// A socket that nobody listens on: dropping the listener closes it and keeps the file.
	drop(std::os::unix::net::UnixListener::bind(&path)?);
	assert!(path.exists());

	let listener = UnixSocketListener::bind(&path)?;

	assert_eq!(listener.path(), path);
	assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);

	return Ok(());
}

#[tokio::test]
async fn socket_does_not_take_over_a_socket_that_a_host_listens_on() -> TestResult {
	let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
	let path = directory.path().join("host.sock");
	let _running = UnixSocketListener::bind(&path)?;

	let error = UnixSocketListener::bind(&path).expect_err("a host listens there");

	assert!(matches!(error, SocketError::AlreadyListening { .. }));
	assert!(path.exists());

	return Ok(());
}

#[tokio::test]
async fn socket_does_not_remove_a_file_that_is_not_a_socket() -> TestResult {
	let directory = tempfile::Builder::new().prefix("jh").tempdir_in("/tmp")?;
	let path: &Path = &directory.path().join("host.sock");
	fs::write(path, "mine")?;

	let error = UnixSocketListener::bind(path).expect_err("the file is not a socket");

	assert!(matches!(error, SocketError::NotASocket { .. }));
	assert_eq!(fs::read_to_string(path)?, "mine");

	return Ok(());
}

#[tokio::test]
async fn socket_topic_numbers_updates_from_one() {
	let topic = Topic::with_retention(DEFAULT_RETENTION);

	assert_eq!(topic.latest_sequence(), 0);
	assert_eq!(topic.publish(json!("a")), 1);
	assert_eq!(topic.publish(json!("b")), 2);
	assert_eq!(topic.latest_sequence(), 2);
}

#[tokio::test]
async fn socket_idempotency_store_forgets_the_oldest_key_beyond_its_capacity() -> TestResult {
	let store = IdempotencyStore::new(2);
	let runs = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&runs);
	let router = Router::new().command("count", move |_| {
		let runs = Arc::clone(&counted);

		return async move { Ok(json!(runs.fetch_add(1, Ordering::SeqCst) + 1)) };
	});

	let handler = router.find_method("count").ok_or("no method")?.handler.clone();

	for key in ["A", "B", "C"] {
		store
			.run(key.to_owned(), "count", None, Caller::default(), Arc::clone(&handler))
			.await?;
	}

	let newest = store
		.run("C".to_owned(), "count", None, Caller::default(), Arc::clone(&handler))
		.await?;
	let forgotten = store
		.run("A".to_owned(), "count", None, Caller::default(), Arc::clone(&handler))
		.await?;

	assert_eq!(newest, json!(3));
	assert_eq!(forgotten, json!(4));

	return Ok(());
}

#[tokio::test]
async fn socket_idempotency_store_evicts_finished_keys_behind_a_request_that_never_ends() -> TestResult {
	let store = Arc::new(IdempotencyStore::new(2));
	let router = Router::new()
		.command("hang", |_| std::future::pending())
		.command("count", |_| async move { Ok(json!(1)) });

	let hang = router.find_method("hang").ok_or("no method")?.handler.clone();
	let count = router.find_method("count").ok_or("no method")?.handler.clone();

	let hanging = Arc::clone(&store);
	let hanging_task =
		tokio::spawn(async move { hanging.run("hang".to_owned(), "hang", None, Caller::default(), hang).await });

	timeout(PATIENCE, async {
		while store.len() < 1 {
			tokio::task::yield_now().await;
		}
	})
	.await?;

	for key in 0..20 {
		store
			.run(format!("key {key}"), "count", None, Caller::default(), Arc::clone(&count))
			.await?;
	}

	// The request that hangs is the oldest key, and it stays. The finished keys
	// behind it go, down to the capacity.
	assert_eq!(store.len(), 2);

	hanging_task.abort();

	return Ok(());
}

/// A command that answers with the name of the client that calls it.
struct CallerName;

impl Method for CallerName {
	const NAME: &'static str = "callerName";
	const CHANGES_STATE: bool = true;

	type Parameters = Empty;
	type Result = Option<String>;
	type Error = NoError;
}

#[tokio::test]
async fn socket_tells_a_command_the_name_that_its_client_gave_at_initialize() -> TestResult {
	let router = add_method_with_caller::<CallerName, _, _, _, _>(Router::new(), &(), |(), _, caller: Caller| {
		return async move { Ok::<_, NoError>(caller.name().map(str::to_owned)) };
	});

	let host = Host::start(router)?;
	let mut named = host.connect().await?;
	let mut unnamed = host.connect_initialized().await?;

	let parameters = InitializeParameters {
		versions: HOST_RANGE,
		capabilities: Capabilities::default(),
		client: Some(ClientInformation { name: "Phone".to_owned() }),
	};

	let _: InitializeResult = success(
		named
			.call(INITIALIZE_METHOD, Some(serde_json::to_value(parameters)?), None)
			.await?,
	)?;

	let named: Option<String> = success(named.call(CallerName::NAME, Some(json!({})), Some("named")).await?)?;
	let unnamed: Option<String> = success(unnamed.call(CallerName::NAME, Some(json!({})), Some("unnamed")).await?)?;

	assert_eq!(named.as_deref(), Some("Phone"));
	assert_eq!(unnamed, None);

	return Ok(());
}

#[tokio::test]
async fn socket_tells_a_subscriber_that_fell_behind_its_retention_to_subscribe_again() -> TestResult {
	let topic = Topic::with_retention(2);
	let (subscription, _) = topic.subscribe(None).map_err(|failure| format!("{failure:?}"))?;
	let (outgoing, mut receiver) = queue();

	// The forwarding task has not run yet, so the subscriber misses updates 1 and 2.
	for number in 1..=4 {
		topic.publish(json!(number));
	}

	tokio::spawn(forward_updates(subscription, SubscriptionIdentifier(7), outgoing));

	let queued = timeout(PATIENCE, receiver.recv()).await?.ok_or("the task sent nothing")?;
	let Frame::Text(text) = queued.frame else {
		return Err("a binary frame".into());
	};

	let Message::Notification(notification) = Message::parse(&text)? else {
		return Err("not a notification".into());
	};

	assert_eq!(notification.method, SUBSCRIPTION_CLOSED_METHOD);
	assert_eq!(notification.parameters, Some(json!({ "subscription": 7 })));

	return Ok(());
}

/// A text that does not fit in a frame, with characters of two bytes and
/// quotation marks, which JSON escapes.
fn long_text() -> String {
	return "ééééééééééééééé\"".repeat(MAXIMUM_PAYLOAD_LENGTH / 31);
}

/// A topic whose snapshot is `payload`, at the sequence number that the topic
/// has.
fn topic_with_snapshot(payload: Value) -> Topic {
	return Topic::with_snapshots(8, 5, move || {
		return Some(Snapshot { sequence: 5, payload: payload.clone().into() });
	});
}

/// A client that takes updates in parts.
async fn connect_with_parts(host: &Host) -> Result<Client, Box<dyn Error>> {
	let mut client = host.connect().await?;

	client
		.initialize_with(HOST_RANGE, Capabilities { streams: false, update_parts: true })
		.await?;

	return Ok(client);
}

/// Checks that the connection of `client` still answers.
async fn assert_open(client: &mut Client) -> TestResult {
	assert_eq!(success::<Value>(client.call("echo", Some(json!("still here")), None).await?)?, json!("still here"));

	return Ok(());
}

#[tokio::test]
async fn socket_sends_a_snapshot_that_does_not_fit_in_a_frame_in_parts() -> TestResult {
	let snapshot = json!({ "text": long_text() });
	let topic = topic_with_snapshot(snapshot.clone());
	let host = Host::start(router(&topic, &Arc::default()))?;
	let mut client = connect_with_parts(&host).await?;

	let result: SubscribeResult = success(client.subscribe("events", None).await?)?;
	topic.publish(json!("after"));

	let mut text = String::new();
	let mut count = 0;

	loop {
		let part = client.receive_part().await?;

		assert_eq!((part.subscription, part.sequence), (result.subscription, 5));
		text.push_str(&part.text);
		count += 1;

		if part.last {
			break;
		}
	}

	assert!(count > 16, "{count} parts of about 1 MiB");
	assert!(serde_json::from_str::<Value>(&text)? == snapshot, "the parts make the snapshot");

	let after = client.receive_update().await?;

	assert_eq!((after.sequence, after.payload), (6, json!("after")));

	return Ok(());
}

/// The client reads nothing until both updates are published, so the long one
/// has filled its places in the queue when the short one comes.
#[tokio::test]
async fn socket_sends_an_update_of_another_topic_between_the_parts_of_a_long_one() -> TestResult {
	let long = Topic::with_retention(DEFAULT_RETENTION);
	let other = Topic::with_retention(DEFAULT_RETENTION);
	let host = Host::start(router(&long, &Arc::default()).topic("other", other.clone()))?;
	let mut client = connect_with_parts(&host).await?;

	success::<SubscribeResult>(client.subscribe("events", None).await?)?;
	success::<SubscribeResult>(client.subscribe("other", None).await?)?;

	long.publish(json!(long_text()));
	sleep(Duration::from_millis(100)).await;
	other.publish(json!("short"));

	let mut parts_before = 0;

	loop {
		let Some(Message::Notification(notification)) = client.receive().await? else {
			return Err("the connection ended".into());
		};

		if notification.method == SUBSCRIPTION_UPDATE_METHOD {
			break;
		}

		parts_before += 1;
	}

	// The places of the queue, the part that the writer holds, and the one that got a place while the short
	// update came.
	assert!(parts_before <= 6, "{parts_before} parts came before the short update");

	return Ok(());
}

#[tokio::test]
async fn socket_refuses_a_snapshot_that_does_not_fit_for_a_client_that_takes_no_parts() -> TestResult {
	let topic = topic_with_snapshot(json!(long_text()));
	let host = Host::start(router(&topic, &Arc::default()))?;
	let mut client = host.connect_initialized().await?;

	let error = failure(client.subscribe("events", None).await?)?;

	assert_eq!(error.code, error_code::MESSAGE_TOO_LONG);
	assert!(matches!(
		SubscribeError::from_error_object(&error),
		Some(SubscribeError::MessageTooLong { length, maximum: MAXIMUM_PAYLOAD_LENGTH }) if length > MAXIMUM_PAYLOAD_LENGTH
	));

	return assert_open(&mut client).await;
}

/// The client then subscribes again, and gets the snapshot or the error of the
/// test above.
#[tokio::test]
async fn socket_closes_a_subscription_whose_update_does_not_fit_for_a_client_that_takes_no_parts() -> TestResult {
	let (host, topic, _) = start()?;
	let mut client = host.connect_initialized().await?;
	let result: SubscribeResult = success(client.subscribe("events", None).await?)?;

	topic.publish(json!(long_text()));

	let Some(Message::Notification(closed)) = client.receive().await? else {
		return Err("the host sent no notification".into());
	};

	assert_eq!(closed.method, SUBSCRIPTION_CLOSED_METHOD);
	assert_eq!(closed.parameters, Some(json!({ "subscription": result.subscription })));

	return assert_open(&mut client).await;
}

#[tokio::test]
async fn socket_answers_with_an_error_when_the_result_does_not_fit_in_a_frame() -> TestResult {
	let topic = Topic::with_retention(DEFAULT_RETENTION);
	let router = router(&topic, &Arc::default()).query("long", |_| async move { Ok(json!(long_text())) });
	let host = Host::start(router)?;
	let mut client = host.connect_initialized().await?;

	let response = client.call("long", None, None).await?;

	assert_eq!(response.identifier, Some(RequestIdentifier::Number(2)));

	let error = failure(response)?;
	let data = error.data.ok_or("no data")?;

	assert_eq!(error.code, error_code::MESSAGE_TOO_LONG);
	assert_eq!(data["maximum"], MAXIMUM_PAYLOAD_LENGTH);
	assert!(data["length"].as_u64() > Some(MAXIMUM_PAYLOAD_LENGTH as u64), "{data}");

	return assert_open(&mut client).await;
}

/// The host repeats what the client sent: the name of a method in the message
/// of the error, and the identifier in every answer.
#[tokio::test]
async fn socket_answers_a_request_whose_own_error_does_not_fit_in_a_frame() -> TestResult {
	let (host, _, _) = start()?;
	let mut client = host.connect_initialized().await?;
	let almost_a_frame = "\u{e000}".repeat((MAXIMUM_PAYLOAD_LENGTH - 60) / 3);

	let method = client.call(&almost_a_frame, None, None).await?;

	assert_eq!(method.identifier, Some(RequestIdentifier::Number(2)));
	assert_eq!(failure(method)?.code, error_code::MESSAGE_TOO_LONG);

	client
		.send(&Request::new(RequestIdentifier::Text(almost_a_frame), "x", None))
		.await?;
	let identifier = client.receive_response().await?;

	assert_eq!(identifier.identifier, None);
	assert_eq!(failure(identifier)?.code, error_code::MESSAGE_TOO_LONG);

	return assert_open(&mut client).await;
}
