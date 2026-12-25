use jade_protocol::Update;
use serde::Serialize;
use serde::Serializer;
use serde_json::Value;
use serde_json::value::RawValue;
use serde_json::value::to_raw_value;
use std::sync::Arc;

/// What an update carries, as the text of its JSON. The log of a topic and
/// every subscriber share one copy of it, because a snapshot or a diff can be
/// long (T-0151).
#[derive(Debug, Clone)]
pub struct Payload(Arc<Box<RawValue>>);

impl Payload {
	/// Writes `value` as JSON.
	///
	/// # Errors
	///
	/// Fails when `value` cannot be written as JSON.
	pub fn new<T>(value: &T) -> Result<Self, serde_json::Error>
	where
		T: Serialize,
	{
		return Ok(Self(Arc::new(to_raw_value(value)?)));
	}

	/// The JSON.
	#[must_use]
	pub fn text(&self) -> &str {
		return self.0.get();
	}
}

impl From<&Update> for Payload {
	fn from(update: &Update) -> Self {
		// An update holds strings, numbers, booleans, lists and objects with
		// string keys, which serde_json always encodes.
		return Self::new(update).expect("an update encodes as JSON");
	}
}

impl From<Value> for Payload {
	fn from(value: Value) -> Self {
		return Self::new(&value).expect("a JSON value encodes as JSON");
	}
}

impl Serialize for Payload {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
	where
		S: Serializer,
	{
		return self.0.serialize(serializer);
	}
}
