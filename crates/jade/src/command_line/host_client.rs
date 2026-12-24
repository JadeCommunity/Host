use super::RequestError;
use jade_protocol::Capabilities;
use jade_protocol::Frame;
use jade_protocol::FrameError;
use jade_protocol::InitializeParameters;
use jade_protocol::Message;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::ResponsePayload;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::method::Initialize;
use jade_protocol::method::Method;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use std::fmt::Display;
use std::process;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;

/// The connection of one command to the host: it sends a request and waits for
/// its answer.
pub(super) struct HostClient {
	reader: OwnedReadHalf,
	writer: OwnedWriteHalf,
	next_identifier: i64,
}

impl HostClient {
	/// Agrees on a protocol version with the host at the other end of
	/// `connection`.
	pub(super) async fn open(connection: UnixStream) -> Result<Self, RequestError> {
		let (reader, writer) = connection.into_split();
		let mut client = Self { reader, writer, next_identifier: 1 };

		let parameters =
			InitializeParameters { versions: SUPPORTED_VERSIONS, capabilities: Capabilities::default(), client: None };

		client.call::<Initialize>(&parameters).await?;

		return Ok(client);
	}

	/// Calls a method, with an idempotency key when it changes state.
	pub(super) async fn call<M>(&mut self, parameters: &M::Parameters) -> Result<M::Result, RequestError>
	where
		M: Method,
		M::Parameters: Sync,
	{
		let identifier = RequestIdentifier::Number(self.next_identifier);
		self.next_identifier += 1;

		let parameters = serde_json::to_value(parameters).map_err(|error| return invalid(&error))?;
		let mut request = Request::new(identifier.clone(), M::NAME, Some(parameters));

		if M::CHANGES_STATE {
			request = request.with_idempotency_key(idempotency_key());
		}

		let frame = Frame::from_json(&request).map_err(|error| return invalid(&error))?;

		write_frame(&mut self.writer, &frame).await.map_err(unreadable)?;

		loop {
			let frame = read_frame(&mut self.reader)
				.await
				.map_err(unreadable)?
				.ok_or(RequestError::Closed)?;

			let Frame::Text(text) = frame else {
				return Err(invalid(&"the host sent a binary frame"));
			};

			let Message::Response(response) = Message::parse(&text).map_err(|error| return invalid(&error))? else {
				continue;
			};

			if response.identifier.as_ref() != Some(&identifier) {
				continue;
			}

			return match response.payload {
				ResponsePayload::Success { result } => {
					serde_json::from_value(result).map_err(|error| return invalid(&error))
				}
				ResponsePayload::Failure { error } => Err(RequestError::Refused(error)),
			};
		}
	}
}

/// A key that no other command uses. A host answers a key that it knows with
/// its first answer, which would be an old one.
fn idempotency_key() -> String {
	let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();

	return format!("jade-{}-{}", process::id(), now.as_nanos());
}

fn invalid(error: &dyn Display) -> RequestError {
	return RequestError::Invalid(error.to_string());
}

/// The connection of a host that ends breaks, or closes between two frames.
fn unreadable(error: FrameError) -> RequestError {
	return match error {
		FrameError::Io(_) => RequestError::Closed,
		other => invalid(&other),
	};
}
