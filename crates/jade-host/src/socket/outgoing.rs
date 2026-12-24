//! The way of a message from the tasks of a connection to its writer.
//!
//! A frame holds at most [`MAXIMUM_PAYLOAD_LENGTH`] bytes, and a transport
//! that gets a longer one fails, which ends the connection. So every message
//! goes through [`Outgoing`], which never queues such a frame (T-0151). An
//! answer that is too long becomes an error with a code of its own. A long
//! update goes in parts to a client that takes them. For any other client, the
//! caller learns that the update does not fit.

use super::payload::Payload;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::MAXIMUM_PAYLOAD_LENGTH;
use jade_protocol::Response;
use jade_protocol::SUBSCRIPTION_CLOSED_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_PART_METHOD;
use jade_protocol::SubscriptionClosed;
use jade_protocol::SubscriptionIdentifier;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::SubscriptionUpdatePart;
use jade_protocol::error_code;
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::sync::mpsc;

/// How many frames wait to be written to one client. A client that reads
/// slowly makes the tasks that answer it wait, and holds nothing else back.
const FRAMES_IN_QUEUE: usize = 256;

/// The most bytes of an update that one part carries. The JSON of the part
/// escapes them again, which makes them at most twice as long.
const PART_LENGTH: usize = 1024 * 1024;

/// How many parts wait to be written to one client, of all its updates. The
/// messages of its other subscriptions wait behind no more than these, and the
/// host holds no more of a long update in frames.
const PARTS_IN_QUEUE: usize = 4;

/// More bytes than a `subscription/update` message has around its payload.
const ENVELOPE_LENGTH: usize = 256;

/// What the host sends when it cannot write a message as JSON.
const UNWRITABLE_MESSAGE: &str =
	r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"the host could not write the message"}}"#;

/// A frame that waits for the writer.
pub(super) struct QueuedFrame {
	pub frame: Frame,

	/// The place of a part, which it keeps until the writer drops the frame.
	_place: Option<Place>,
}

/// One of the [`PARTS_IN_QUEUE`] places of a connection. It is free again when
/// this drops, also when the task that waits to queue the part is aborted.
struct Place {
	places: Arc<Semaphore>,
}

impl Place {
	/// Waits for a free place. Nothing closes the semaphore, so there is always
	/// one in the end.
	async fn take(places: &Arc<Semaphore>) -> Option<Self> {
		places.acquire().await.ok()?.forget();

		return Some(Self { places: Arc::clone(places) });
	}
}

impl Drop for Place {
	fn drop(&mut self) {
		self.places.add_permits(1);
	}
}

/// An update that does not fit in a frame, for a client that takes no parts.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct TooLong;

/// The side of the queue that the tasks of a connection hold.
#[derive(Clone)]
pub(super) struct Outgoing {
	frames: mpsc::Sender<QueuedFrame>,

	/// The places for parts, when the client takes updates in parts.
	parts: Option<Arc<Semaphore>>,
}

/// The queue of a connection whose client takes no parts yet.
pub(super) fn queue() -> (Outgoing, mpsc::Receiver<QueuedFrame>) {
	let (frames, receiver) = mpsc::channel(FRAMES_IN_QUEUE);

	return (Outgoing { frames, parts: None }, receiver);
}

/// A notification whose parameters go to the text as they are, without a
/// [`serde_json::Value`] in between, which would be a copy of them.
#[derive(Serialize)]
struct Notification<'a, T> {
	jsonrpc: &'static str,
	method: &'static str,
	#[serde(rename = "params")]
	parameters: &'a T,
}

impl Outgoing {
	/// The client said that it takes updates in parts. The clones made after
	/// this send them.
	pub(super) fn take_parts(&mut self) {
		self.parts = Some(Arc::new(Semaphore::new(PARTS_IN_QUEUE)));
	}

	/// Answers a request. An answer that does not fit in a frame becomes the
	/// error that says so, and fails that request only.
	pub(super) async fn answer(&self, response: Response) {
		let frame = encode(&response);

		let Some(length) = excessive_length(&frame) else {
			self.send(frame, None).await;

			return;
		};

		drop(frame);

		let error = too_long(length);
		let mut frame = encode(&Response::failure(response.identifier, error.clone()));

		// The client chose the identifier, and one can fill a frame by itself.
		if excessive_length(&frame).is_some() {
			frame = encode(&Response::failure(None, error));
		}

		self.send(frame, None).await;
	}

	/// Why a subscription cannot start with `payload`, when the client could
	/// not get it.
	pub(super) fn refuse(&self, payload: &Payload) -> Option<ErrorObject> {
		let length = payload.text().len() + ENVELOPE_LENGTH;

		return (self.parts.is_none() && length > MAXIMUM_PAYLOAD_LENGTH).then(|| return too_long(length));
	}

	/// Sends an update of a subscription, in parts when it is long and the
	/// client takes them. The caller sends the updates of one subscription one
	/// after the other, so the parts of two of them never mix.
	pub(super) async fn update(
		&self,
		subscription: SubscriptionIdentifier,
		sequence: u64,
		payload: &Payload,
	) -> Result<(), TooLong> {
		if let Some(places) = &self.parts
			&& payload.text().len() > PART_LENGTH
		{
			self.update_in_parts(subscription, sequence, payload.text(), places).await;

			return Ok(());
		}

		let frame = notification(SUBSCRIPTION_UPDATE_METHOD, &SubscriptionUpdate { subscription, sequence, payload });

		if excessive_length(&frame).is_some() {
			return Err(TooLong);
		}

		self.send(frame, None).await;

		return Ok(());
	}

	/// Tells the client that a subscription ended on this side.
	pub(super) async fn closed(&self, subscription: SubscriptionIdentifier) {
		self.send(notification(SUBSCRIPTION_CLOSED_METHOD, &SubscriptionClosed { subscription }), None)
			.await;
	}

	async fn update_in_parts(
		&self,
		subscription: SubscriptionIdentifier,
		sequence: u64,
		text: &str,
		places: &Arc<Semaphore>,
	) {
		let mut rest = text;

		while !rest.is_empty() {
			let (part, after) = rest.split_at(rest.floor_char_boundary(PART_LENGTH));
			rest = after;

			let place = Place::take(places).await;
			let parameters =
				SubscriptionUpdatePart { subscription, sequence, text: part.to_owned(), last: rest.is_empty() };

			self.send(notification(SUBSCRIPTION_UPDATE_PART_METHOD, &parameters), place)
				.await;
		}
	}

	/// Queues a frame for the writer. When the writer is gone the connection is
	/// ending, and the frame has no reader.
	async fn send(&self, frame: Frame, place: Option<Place>) {
		let _ = self.frames.send(QueuedFrame { frame, _place: place }).await;
	}
}

fn encode<T>(message: &T) -> Frame
where
	T: Serialize,
{
	return Frame::from_json(message).unwrap_or_else(|_| return Frame::Text(UNWRITABLE_MESSAGE.to_owned()));
}

fn notification<T>(method: &'static str, parameters: &T) -> Frame
where
	T: Serialize,
{
	return encode(&Notification { jsonrpc: "2.0", method, parameters });
}

/// The length of the payload of `frame`, when a transport refuses it.
fn excessive_length(frame: &Frame) -> Option<usize> {
	let length = match frame {
		Frame::Text(text) => text.len(),
		Frame::Binary(bytes) => bytes.len(),
	};

	return (length > MAXIMUM_PAYLOAD_LENGTH).then_some(length);
}

fn too_long(length: usize) -> ErrorObject {
	return ErrorObject::new(
		error_code::MESSAGE_TOO_LONG,
		format!("the message has {length} bytes, and a frame holds at most {MAXIMUM_PAYLOAD_LENGTH}"),
	)
	.with_data(json!({ "length": length, "maximum": MAXIMUM_PAYLOAD_LENGTH }));
}
