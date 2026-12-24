//! The methods of the socket itself, which T-0005 built.

use super::Method;
use super::MethodError;
use super::NoError;
use crate::ErrorObject;
use crate::INITIALIZE_METHOD;
use crate::InitializeParameters;
use crate::InitializeResult;
use crate::NoCommonVersion;
use crate::SUBSCRIBE_METHOD;
use crate::SubscribeParameters;
use crate::SubscribeResult;
use crate::UNSUBSCRIBE_METHOD;
use crate::UnsubscribeParameters;
use crate::error_code;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

/// `initialize`: the first request of a connection, where the client and the
/// host agree on a protocol version (D-0035, T-0005).
#[derive(Debug, Clone, Copy)]
pub struct Initialize;

impl Method for Initialize {
	const NAME: &'static str = INITIALIZE_METHOD;
	const CHANGES_STATE: bool = false;

	type Parameters = InitializeParameters;
	type Result = InitializeResult;
	type Error = NoCommonVersion;
}

impl MethodError for NoCommonVersion {
	fn code(&self) -> i64 {
		return error_code::NO_COMMON_VERSION;
	}
}

/// `subscribe`: starts a subscription to a topic (D-0083, T-0005).
#[derive(Debug, Clone, Copy)]
pub struct Subscribe;

impl Method for Subscribe {
	const NAME: &'static str = SUBSCRIBE_METHOD;
	const CHANGES_STATE: bool = false;

	type Parameters = SubscribeParameters;
	type Result = SubscribeResult;
	type Error = SubscribeError;
}

/// The errors of `subscribe`, in the shape that T-0005 gave them: the code
/// says which error it is, and the data, untagged, holds its fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum SubscribeError {
	/// The host no longer keeps the updates after the sequence number the
	/// client gave. The client subscribes again without one, and gets a
	/// snapshot.
	#[error("the host no longer keeps the updates after that sequence number")]
	BehindRetention {
		/// The oldest sequence number that the topic keeps.
		oldest_sequence: u64,
	},

	/// The client gave a sequence number that the topic never reached, as
	/// after the host lost its state.
	#[error("that sequence number is ahead of the topic")]
	AheadOfTopic {
		/// The newest sequence number of the topic.
		latest_sequence: u64,
	},

	/// The snapshot that the subscription starts with does not fit in a frame,
	/// and the client does not take updates in parts (T-0151).
	#[error("the message has {length} bytes, and a frame holds at most {maximum}")]
	MessageTooLong { length: usize, maximum: usize },

	/// The host has no topic with that name. The error has no data.
	#[error("there is no such topic")]
	UnknownTopic,
}

impl MethodError for SubscribeError {
	fn code(&self) -> i64 {
		return match self {
			Self::BehindRetention { .. } | Self::AheadOfTopic { .. } => error_code::RESYNCHRONIZATION_REQUIRED,
			Self::MessageTooLong { .. } => error_code::MESSAGE_TOO_LONG,
			Self::UnknownTopic => error_code::UNKNOWN_TOPIC,
		};
	}

	fn to_error_object(&self) -> Result<ErrorObject, serde_json::Error> {
		let error = ErrorObject::new(self.code(), self.to_string());

		if matches!(self, Self::UnknownTopic) {
			return Ok(error);
		}

		return Ok(error.with_data(serde_json::to_value(self)?));
	}

	fn from_error_object(error: &ErrorObject) -> Option<Self> {
		if error.code == error_code::UNKNOWN_TOPIC {
			return Some(Self::UnknownTopic);
		}

		return error
			.data
			.as_ref()
			.and_then(|data| Self::deserialize(data).ok())
			.filter(|decoded| return decoded.code() == error.code);
	}
}

/// `unsubscribe`: ends a subscription. Its result is `null`, and a
/// subscription that the connection does not have is an invalid parameter
/// (T-0005).
#[derive(Debug, Clone, Copy)]
pub struct Unsubscribe;

impl Method for Unsubscribe {
	const NAME: &'static str = UNSUBSCRIBE_METHOD;
	const CHANGES_STATE: bool = false;

	type Parameters = UnsubscribeParameters;
	type Result = ();
	type Error = NoError;
}
