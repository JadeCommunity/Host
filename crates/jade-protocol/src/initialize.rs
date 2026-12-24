use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

/// The method that a client calls first, on every connection.
pub const INITIALIZE_METHOD: &str = "initialize";

/// The versions of the protocol that this build speaks.
///
/// - Version 1 is the first. Every session belongs to a project.
/// - Version 2 has sessions without a project (D-0143). A client of version 1
///   cannot decode a list that holds one, so no build speaks both.
pub const SUPPORTED_VERSIONS: VersionRange = VersionRange { minimum: ProtocolVersion(2), maximum: ProtocolVersion(2) };

/// A version of the protocol. A new version changes what the two sides can
/// say to each other, and a client and a host agree on one when they connect
/// (D-0035).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ProtocolVersion(pub u32);

/// The versions that one side supports, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VersionRange {
	pub minimum: ProtocolVersion,
	pub maximum: ProtocolVersion,
}

impl VersionRange {
	/// The highest version that both ranges include, if there is one. A range
	/// whose minimum is above its maximum includes no version.
	#[must_use]
	pub fn highest_common(&self, other: &Self) -> Option<ProtocolVersion> {
		let lowest = self.minimum.max(other.minimum);
		let highest = self.maximum.min(other.maximum);

		return (lowest <= highest).then_some(highest);
	}
}

/// What one side can do beyond the base protocol. A side leaves out the
/// capabilities it does not know, and the other side reads them as off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
	/// Binary frames that carry streams, with credits (D-0053). No host
	/// supports them before M-0002.
	#[serde(default)]
	pub streams: bool,

	/// Updates that arrive in parts, as `subscription/updatePart` (T-0151). A
	/// client that lists it puts them together. For one that does not, the host
	/// refuses a subscription whose snapshot does not fit in a frame.
	#[serde(default)]
	pub update_parts: bool,
}

/// Who a client says it is (D-0097).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClientInformation {
	/// A name for people, such as the name of the device or of the
	/// application. The host stamps the client's answers to permission
	/// requests and questions with it. Nothing checks it in M-0001 (D-0048).
	pub name: String,
}

/// The parameters of `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParameters {
	/// The versions the client supports.
	pub versions: VersionRange,
	pub capabilities: Capabilities,

	/// Who the client is. A client that leaves it out answers with no name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub client: Option<ClientInformation>,
}

/// The identifier of one run of the host, made when the host starts (D-0081).
///
/// A client that reconnects compares it with the one it had, to tell a
/// dropped connection from a host that restarted. The value is opaque.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct RunIdentifier(String);

impl RunIdentifier {
	#[must_use]
	pub fn new(value: impl Into<String>) -> Self {
		return Self(value.into());
	}

	#[must_use]
	pub fn as_str(&self) -> &str {
		return &self.0;
	}
}

/// The result of `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
	/// The version that both sides use from now on.
	pub version: ProtocolVersion,

	/// The capabilities of the host. A feature works only when both sides list
	/// it.
	pub capabilities: Capabilities,

	/// The run of the host that answered. It changes every time the host
	/// starts, and the host forgets the idempotency keys of the run before
	/// (D-0081).
	pub run: RunIdentifier,
}

/// The data of the error that answers `initialize` when the ranges do not
/// overlap. It names both ranges, so that the client can tell the person
/// which side to update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[error("the client and the host share no protocol version")]
pub struct NoCommonVersion {
	pub client: VersionRange,
	pub host: VersionRange,
}
