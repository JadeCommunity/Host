use crate::Frame;
use crate::MAXIMUM_PAYLOAD_LENGTH;
use crate::error_code;
use schemars::JsonSchema;
use schemars::Schema;
use schemars::SchemaGenerator;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use serde::de::Error as _;
#[cfg(feature = "framing")]
use serde::de::IgnoredAny;
#[cfg(feature = "framing")]
use serde::de::MapAccess;
#[cfg(feature = "framing")]
use serde::de::Visitor;
use serde_json::Value;
use serde_json::json;
use std::borrow::Cow;
use std::fmt;

/// The `jsonrpc` member, which always holds `"2.0"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct JSONRPCVersion;

impl Serialize for JSONRPCVersion {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
	where
		S: Serializer,
	{
		return serializer.serialize_str("2.0");
	}
}

impl<'de> Deserialize<'de> for JSONRPCVersion {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: Deserializer<'de>,
	{
		let text = String::deserialize(deserializer)?;

		if text != "2.0" {
			return Err(D::Error::custom("the jsonrpc member must be \"2.0\""));
		}

		return Ok(Self);
	}
}

impl JsonSchema for JSONRPCVersion {
	fn schema_name() -> Cow<'static, str> {
		return Cow::Borrowed("JSONRPCVersion");
	}

	fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
		return schemars::json_schema!({ "description": "The version of JSON-RPC, always 2.0.", "const": "2.0" });
	}
}

/// The identifier that ties a response to its request.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RequestIdentifier {
	Number(i64),
	Text(String),
}

#[cfg(feature = "framing")]
impl RequestIdentifier {
	/// The identifier of the request whose JSON begins with `beginning`. Nothing
	/// when the member `id` does not end in it.
	pub(crate) fn at_the_beginning_of(beginning: &[u8]) -> Option<Self> {
		let mut identifier = None;

		// The JSON is cut, so this always fails, after the member was found or not.
		let _ = serde_json::Deserializer::from_slice(beginning).deserialize_map(FindIdentifier(&mut identifier));

		return identifier;
	}
}

/// Reads the members of a message up to its identifier.
#[cfg(feature = "framing")]
struct FindIdentifier<'a>(&'a mut Option<RequestIdentifier>);

#[cfg(feature = "framing")]
impl<'de> Visitor<'de> for FindIdentifier<'_> {
	type Value = ();

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return formatter.write_str("a message");
	}

	fn visit_map<A>(self, mut members: A) -> Result<(), A::Error>
	where
		A: MapAccess<'de>,
	{
		while let Some(name) = members.next_key::<String>()? {
			if name == "id" {
				*self.0 = Some(members.next_value()?);

				return Ok(());
			}

			members.next_value::<IgnoredAny>()?;
		}

		return Ok(());
	}
}

/// A JSON-RPC 2.0 request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
	jsonrpc: JSONRPCVersion,

	#[serde(rename = "id")]
	pub identifier: RequestIdentifier,

	pub method: String,

	#[serde(rename = "params", default, skip_serializing_if = "Option::is_none")]
	pub parameters: Option<Value>,

	/// The key that makes a retry of a state-changing request safe (D-0041).
	/// It is a member of the request, next to `method`, and not part of the
	/// parameters. The host answers a repeated key with the first result.
	#[serde(rename = "idempotencyKey", default, skip_serializing_if = "Option::is_none")]
	pub idempotency_key: Option<String>,
}

impl Request {
	#[must_use]
	pub fn new(identifier: RequestIdentifier, method: impl Into<String>, parameters: Option<Value>) -> Self {
		return Self { jsonrpc: JSONRPCVersion, identifier, method: method.into(), parameters, idempotency_key: None };
	}

	#[must_use]
	pub fn with_idempotency_key(mut self, key: impl Into<String>) -> Self {
		self.idempotency_key = Some(key.into());

		return self;
	}
}

/// A JSON-RPC 2.0 notification: a request that has no identifier and gets no
/// response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Notification {
	jsonrpc: JSONRPCVersion,
	pub method: String,

	#[serde(rename = "params", default, skip_serializing_if = "Option::is_none")]
	pub parameters: Option<Value>,
}

impl Notification {
	#[must_use]
	pub fn new(method: impl Into<String>, parameters: Option<Value>) -> Self {
		return Self { jsonrpc: JSONRPCVersion, method: method.into(), parameters };
	}
}

/// The error of a failed request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorObject {
	pub code: i64,
	pub message: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub data: Option<Value>,
}

impl ErrorObject {
	#[must_use]
	pub fn new(code: i64, message: impl Into<String>) -> Self {
		return Self { code, message: message.into(), data: None };
	}

	#[must_use]
	pub fn with_data(mut self, data: Value) -> Self {
		self.data = Some(data);

		return self;
	}

	/// The error for a message of `length` bytes, which no frame carries
	/// ([`Frame::excessive_length`]). It has the code
	/// [`MESSAGE_TOO_LONG`](error_code::MESSAGE_TOO_LONG).
	#[must_use]
	pub fn message_too_long(length: usize) -> Self {
		return Self::new(
			error_code::MESSAGE_TOO_LONG,
			format!("the message has {length} bytes, and a frame holds at most {MAXIMUM_PAYLOAD_LENGTH}"),
		)
		.with_data(json!({ "length": length, "maximum": MAXIMUM_PAYLOAD_LENGTH }));
	}
}

impl fmt::Display for ErrorObject {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return write!(formatter, "{} ({})", self.message, self.code);
	}
}

impl std::error::Error for ErrorObject {}

/// What a response carries: a result or an error, never both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ResponsePayload {
	Success { result: Value },
	Failure { error: ErrorObject },
}

/// A JSON-RPC 2.0 response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
	jsonrpc: JSONRPCVersion,

	/// `None` when the host could not read the identifier of the request.
	#[serde(rename = "id")]
	pub identifier: Option<RequestIdentifier>,

	#[serde(flatten)]
	pub payload: ResponsePayload,
}

impl Response {
	#[must_use]
	pub const fn success(identifier: RequestIdentifier, result: Value) -> Self {
		return Self {
			jsonrpc: JSONRPCVersion,
			identifier: Some(identifier),
			payload: ResponsePayload::Success { result },
		};
	}

	#[must_use]
	pub const fn failure(identifier: Option<RequestIdentifier>, error: ErrorObject) -> Self {
		return Self { jsonrpc: JSONRPCVersion, identifier, payload: ResponsePayload::Failure { error } };
	}

	/// Answers a request with the outcome of running it.
	#[must_use]
	pub fn from_outcome(identifier: RequestIdentifier, outcome: Result<Value, ErrorObject>) -> Self {
		return match outcome {
			Ok(result) => Self::success(identifier, result),
			Err(error) => Self::failure(Some(identifier), error),
		};
	}
}

/// A JSON-RPC 2.0 message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Message {
	Request(Request),
	Notification(Notification),
	Response(Response),
}

impl Message {
	/// Reads the message in a text frame. Batches are not supported.
	///
	/// # Errors
	///
	/// Returns the error to answer with: a parse error when the text is not
	/// JSON, and an invalid request error when it is JSON that is not a
	/// message.
	pub fn parse(text: &str) -> Result<Self, ErrorObject> {
		let value: Value = serde_json::from_str(text)
			.map_err(|error| ErrorObject::new(error_code::PARSE_ERROR, format!("the text is not JSON: {error}")))?;

		let invalid = |error: serde_json::Error| {
			return ErrorObject::new(
				error_code::INVALID_REQUEST,
				format!("the JSON is not a JSON-RPC 2.0 message: {error}"),
			);
		};

		let Some(object) = value.as_object() else {
			return Err(ErrorObject::new(
				error_code::INVALID_REQUEST,
				"a message is a JSON object, and batches are not supported",
			));
		};

		if object.contains_key("method") && object.contains_key("id") {
			return serde_json::from_value(value).map(Self::Request).map_err(invalid);
		}

		if object.contains_key("method") {
			return serde_json::from_value(value).map(Self::Notification).map_err(invalid);
		}

		return serde_json::from_value(value).map(Self::Response).map_err(invalid);
	}
}

impl Frame {
	/// Makes a text frame that holds `message` as JSON.
	///
	/// # Errors
	///
	/// Returns an error when the message cannot be written as JSON.
	pub fn from_json<T>(message: &T) -> Result<Self, serde_json::Error>
	where
		T: Serialize,
	{
		return serde_json::to_string(message).map(Self::Text);
	}
}
