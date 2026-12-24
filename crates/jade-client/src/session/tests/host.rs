//! A host that sends what a test script says, and nothing else. The real host
//! sends every update once and in order, so a test that needs a gap has to
//! build one.

use jade_protocol::Capabilities;
use jade_protocol::Frame;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeResult;
use jade_protocol::Message;
use jade_protocol::Notification;
use jade_protocol::Response;
use jade_protocol::RunIdentifier;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::SubscribeParameters;
use jade_protocol::SubscribeResult;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::location::socket_path_in;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde::Serialize;
use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::task::JoinSet;

/// What the host sends after it answers a `subscribe`, as `(sequence,
/// payload)`, given the sequence number that the client subscribed from.
type Script = dyn Fn(Option<u64>) -> Vec<(u64, Value)> + Send + Sync;

pub struct ScriptedHost {
	/// The sequence number of each `subscribe` that reached the host, in order.
	pub subscriptions: Arc<Mutex<Vec<Option<u64>>>>,

	socket: PathBuf,
	task: JoinHandle<()>,
}

impl ScriptedHost {
	/// Serves on the socket of `state_directory`, as run `run` of a host.
	pub fn start(
		state_directory: &Path,
		run: &str,
		script: impl Fn(Option<u64>) -> Vec<(u64, Value)> + Send + Sync + 'static,
	) -> Result<Self, Box<dyn Error>> {
		fs::create_dir_all(state_directory)?;

		let socket = socket_path_in(state_directory);
		let listener = UnixListener::bind(&socket)?;
		let subscriptions = Arc::new(Mutex::new(Vec::new()));

		let task =
			tokio::spawn(accept(listener, RunIdentifier::new(run), Arc::new(script), Arc::clone(&subscriptions)));

		return Ok(Self { subscriptions, socket, task });
	}

	/// What `subscriptions` holds now.
	pub fn subscribed_from(&self) -> Vec<Option<u64>> {
		return self.subscriptions.lock().unwrap_or_else(PoisonError::into_inner).clone();
	}

	/// Stops the host as a crash does: the connections close and the socket
	/// goes away.
	pub async fn stop(self) {
		self.task.abort();

		// Waits until the listener is dropped.
		let _ = self.task.await;
		let _ = fs::remove_file(&self.socket);
	}
}

async fn accept(
	listener: UnixListener,
	run: RunIdentifier,
	script: Arc<Script>,
	subscriptions: Arc<Mutex<Vec<Option<u64>>>>,
) {
	// Dropping the set ends the connections with the host.
	let mut connections = JoinSet::new();

	while let Ok((stream, _)) = listener.accept().await {
		let (run, script, subscriptions) = (run.clone(), Arc::clone(&script), Arc::clone(&subscriptions));

		connections.spawn(async move {
			let _ = serve(stream, run, script, subscriptions).await;
		});
	}
}

async fn serve(
	stream: UnixStream,
	run: RunIdentifier,
	script: Arc<Script>,
	subscriptions: Arc<Mutex<Vec<Option<u64>>>>,
) -> Result<(), Box<dyn Error>> {
	let (mut reader, mut writer) = stream.into_split();
	let mut next_subscription = 1;

	while let Some(frame) = read_frame(&mut reader).await? {
		let Frame::Text(text) = frame else {
			continue;
		};

		let Ok(Message::Request(request)) = Message::parse(&text) else {
			continue;
		};

		let result = match request.method.as_str() {
			INITIALIZE_METHOD => to_value(&InitializeResult {
				version: SUPPORTED_VERSIONS.maximum,
				capabilities: Capabilities::default(),
				run: run.clone(),
			})?,
			SUBSCRIBE_METHOD => {
				let parameters: SubscribeParameters =
					serde_json::from_value(request.parameters.clone().unwrap_or_default())?;
				let subscription = SubscriptionIdentifier(next_subscription);
				next_subscription += 1;

				subscriptions
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.push(parameters.last_sequence);

				let answer = to_value(&SubscribeResult { subscription, latest_sequence: 0 })?;
				send(&mut writer, &Response::success(request.identifier, answer)).await?;

				for (sequence, payload) in script(parameters.last_sequence) {
					let update = to_value(&SubscriptionUpdate { subscription, sequence, payload })?;
					send(&mut writer, &Notification::new(SUBSCRIPTION_UPDATE_METHOD, Some(update))).await?;
				}

				continue;
			}
			_ => Value::Null,
		};

		send(&mut writer, &Response::success(request.identifier, result)).await?;
	}

	return Ok(());
}

fn to_value<T>(value: &T) -> Result<Value, serde_json::Error>
where
	T: Serialize,
{
	return serde_json::to_value(value);
}

async fn send<T>(writer: &mut tokio::net::unix::OwnedWriteHalf, message: &T) -> Result<(), Box<dyn Error>>
where
	T: Serialize + Sync,
{
	write_frame(writer, &Frame::from_json(message)?).await?;

	return Ok(());
}
