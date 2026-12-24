//! A client for the tests that talk to a host: it calls methods and keeps the
//! updates that arrive while it waits for a response.

use jade_protocol::Capabilities;
use jade_protocol::ClientInformation;
use jade_protocol::Frame;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::Message;
use jade_protocol::Notification;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::ResponsePayload;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_PART_METHOD;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::SubscriptionUpdatePart;
use jade_protocol::Update;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;

/// The next idempotency key. The host keeps the keys of every client, so the
/// clients share the count.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A client of the host, with the name that it gives in `initialize`
/// (D-0097).
pub struct Client {
	reader: OwnedReadHalf,
	writer: OwnedWriteHalf,
	next_identifier: i64,
	updates: VecDeque<Update>,

	/// The JSON of the update of each subscription that is arriving in parts, as
	/// far as it came (T-0151).
	parts: HashMap<SubscriptionIdentifier, String>,
}

impl Client {
	pub async fn connect(socket: &Path, name: &str) -> Self {
		let stream = UnixStream::connect(socket).await.expect("the client connects");
		let (reader, writer) = stream.into_split();
		let mut client = Self { reader, writer, next_identifier: 1, updates: VecDeque::new(), parts: HashMap::new() };

		let initialize = InitializeParameters {
			versions: SUPPORTED_VERSIONS,
			capabilities: Capabilities { update_parts: true, ..Capabilities::default() },
			client: Some(ClientInformation { name: name.to_owned() }),
		};

		client
			.call(INITIALIZE_METHOD, serde_json::to_value(initialize).expect("the parameters encode"))
			.await;

		return client;
	}

	/// Calls a method and returns its result. The method must succeed.
	pub async fn call(&mut self, method: &str, parameters: Value) -> Value {
		let identifier = self.next_identifier;
		self.next_identifier += 1;

		self.send(identifier, method, parameters).await;

		loop {
			match self.receive().await {
				Message::Response(response) if response.identifier == Some(RequestIdentifier::Number(identifier)) => {
					let ResponsePayload::Success { result } = response.payload else {
						panic!("{method} failed: {:?}", response.payload);
					};

					return result;
				}
				Message::Notification(notification) => {
					let update = self.update_of(notification);
					self.updates.extend(update);
				}
				_ => {}
			}
		}
	}

	pub async fn next_update(&mut self) -> Update {
		if let Some(update) = self.updates.pop_front() {
			return update;
		}

		loop {
			if let Message::Notification(notification) = self.receive().await
				&& let Some(update) = self.update_of(notification)
			{
				return update;
			}
		}
	}

	/// The update that a notification completes, or nothing for a part that
	/// others follow.
	fn update_of(&mut self, notification: Notification) -> Option<Update> {
		let parameters = notification.parameters.expect("the parameters of a notification");

		if notification.method == SUBSCRIPTION_UPDATE_METHOD {
			let update: SubscriptionUpdate = serde_json::from_value(parameters).expect("the update decodes");

			return Some(update.payload);
		}

		assert_eq!(notification.method, SUBSCRIPTION_UPDATE_PART_METHOD, "{parameters}");

		let part: SubscriptionUpdatePart = serde_json::from_value(parameters).expect("the part decodes");
		let text = self.parts.entry(part.subscription).or_default();

		text.push_str(&part.text);

		if !part.last {
			return None;
		}

		let text = self.parts.remove(&part.subscription).unwrap_or_default();

		return Some(serde_json::from_str(&text).expect("the update of the parts decodes"));
	}

	async fn send(&mut self, identifier: i64, method: &str, parameters: Value) {
		let key = format!("test-{}", NEXT_KEY.fetch_add(1, Ordering::Relaxed));
		let request = Request::new(RequestIdentifier::Number(identifier), method, Some(parameters));
		let frame = Frame::from_json(&request.with_idempotency_key(key)).expect("the request encodes");

		write_frame(&mut self.writer, &frame).await.expect("the request is sent");
	}

	async fn receive(&mut self) -> Message {
		let frame = read_frame(&mut self.reader)
			.await
			.expect("a frame reads")
			.expect("the host keeps the connection");

		let Frame::Text(text) = frame else {
			panic!("the host sent a binary frame");
		};

		return Message::parse(&text).expect("the message parses");
	}
}
