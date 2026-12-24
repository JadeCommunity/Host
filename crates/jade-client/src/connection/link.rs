//! One connection to the host's socket: the handshake, and the two tasks that
//! read and write frames.

use crate::ClientConfiguration;
use jade_protocol::Capabilities;
use jade_protocol::ClientInformation;
use jade_protocol::Frame;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::InitializeResult;
use jade_protocol::Message;
use jade_protocol::NoCommonVersion;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::ResponsePayload;
use jade_protocol::method::MethodError;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde::Serialize;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::timeout;

/// How many incoming frames wait for the connection task.
const INCOMING_CAPACITY: usize = 256;

/// The request identifier of `initialize`. The identifiers of later requests
/// start above it.
const INITIALIZE_IDENTIFIER: i64 = 0;

/// What the reading and writing tasks report.
#[derive(Debug)]
pub enum Incoming {
	Frame(Frame),

	/// The connection ended, from either side or because a transport failed.
	Closed,
}

/// Why an attempt to connect did not give a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
	/// The host is not there, did not answer in time, or answered something
	/// that is not an `initialize` result. The client tries again.
	Unavailable,

	/// The host speaks no version that the client does. Trying again changes
	/// nothing.
	VersionNotSupported(NoCommonVersion),
}

/// An open connection that has finished `initialize`. Dropping it closes the
/// socket.
#[derive(Debug)]
pub struct Link {
	outgoing: mpsc::UnboundedSender<Frame>,
	pub incoming: mpsc::Receiver<Incoming>,

	/// Aborts the reading and writing tasks when the link is dropped.
	_tasks: JoinSet<()>,
}

impl Link {
	/// Connects to the socket and runs `initialize`.
	pub async fn establish(configuration: &ClientConfiguration) -> Result<(Self, InitializeResult), Refusal> {
		let attempt = async {
			let stream = UnixStream::connect(&configuration.socket_path)
				.await
				.map_err(|_| return Refusal::Unavailable)?;

			let (mut reader, mut writer) = stream.into_split();
			let result = initialize(&mut reader, &mut writer, configuration).await?;

			return Ok((reader, writer, result));
		};

		let (reader, writer, result) = timeout(configuration.handshake_timeout, attempt)
			.await
			.map_err(|_| return Refusal::Unavailable)??;

		return Ok((Self::spawn(reader, writer), result));
	}

	/// Queues a message for the writing task. A message that cannot be queued
	/// belongs to a connection that already ended, and the reading task reports
	/// that with [`Incoming::Closed`].
	pub fn send<T>(&self, message: &T)
	where
		T: Serialize + Sync,
	{
		if let Ok(frame) = Frame::from_json(message) {
			let _ = self.outgoing.send(frame);
		}
	}

	fn spawn(reader: OwnedReadHalf, writer: OwnedWriteHalf) -> Self {
		let (outgoing, queue) = mpsc::unbounded_channel();
		let (events, incoming) = mpsc::channel(INCOMING_CAPACITY);

		let mut tasks = JoinSet::new();
		tasks.spawn(read_frames(reader, events.clone()));
		tasks.spawn(write_frames(writer, queue, events));

		return Self { outgoing, incoming, _tasks: tasks };
	}
}

async fn initialize(
	reader: &mut OwnedReadHalf,
	writer: &mut OwnedWriteHalf,
	configuration: &ClientConfiguration,
) -> Result<InitializeResult, Refusal> {
	let client = configuration.name.clone().map(|name| return ClientInformation { name });
	let capabilities = Capabilities { update_parts: true, ..Capabilities::default() };
	let parameters = InitializeParameters { versions: configuration.versions, capabilities, client };
	let request = Request::new(
		RequestIdentifier::Number(INITIALIZE_IDENTIFIER),
		INITIALIZE_METHOD,
		serde_json::to_value(parameters).ok(),
	);

	let frame = Frame::from_json(&request).map_err(|_| return Refusal::Unavailable)?;
	write_frame(writer, &frame).await.map_err(|_| return Refusal::Unavailable)?;

	loop {
		let text = match read_frame(reader).await {
			Ok(Some(Frame::Text(text))) => text,
			Ok(Some(Frame::Binary(_))) => continue,
			Err(error) if error.is_recoverable() => continue,
			Ok(None) | Err(_) => return Err(Refusal::Unavailable),
		};

		let Ok(Message::Response(response)) = Message::parse(&text) else {
			continue;
		};

		if response.identifier != Some(RequestIdentifier::Number(INITIALIZE_IDENTIFIER)) {
			continue;
		}

		return match response.payload {
			ResponsePayload::Success { result } => {
				serde_json::from_value(result).map_err(|_| return Refusal::Unavailable)
			}
			ResponsePayload::Failure { error } => {
				Err(NoCommonVersion::from_error_object(&error)
					.map_or(Refusal::Unavailable, Refusal::VersionNotSupported))
			}
		};
	}
}

async fn read_frames(mut reader: OwnedReadHalf, events: mpsc::Sender<Incoming>) {
	loop {
		match read_frame(&mut reader).await {
			Ok(Some(frame)) => {
				if events.send(Incoming::Frame(frame)).await.is_err() {
					return;
				}
			}
			Err(error) if error.is_recoverable() => {}
			Ok(None) | Err(_) => break,
		}
	}

	// The connection task is gone when this fails, and nobody needs the news.
	let _ = events.send(Incoming::Closed).await;
}

async fn write_frames(
	mut writer: OwnedWriteHalf,
	mut queue: mpsc::UnboundedReceiver<Frame>,
	events: mpsc::Sender<Incoming>,
) {
	while let Some(frame) = queue.recv().await {
		if write_frame(&mut writer, &frame).await.is_err() {
			break;
		}
	}

	// A queue that ended means the link was dropped, and then nobody listens.
	let _ = events.send(Incoming::Closed).await;
}
