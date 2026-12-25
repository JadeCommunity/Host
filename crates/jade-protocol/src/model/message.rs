use crate::ContentBlock;
use crate::MessageIdentifier;
use crate::SessionIdentifier;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// Who wrote a message.
	pub enum MessageRole {
		/// The person, through a prompt.
		User = "user",

		/// The agent.
		Assistant = "assistant",
	}
}

/// A message of a session's transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptMessage {
	pub identifier: MessageIdentifier,
	pub role: MessageRole,

	/// The blocks of the message, in order.
	pub content: Vec<ContentBlock>,
}

/// The update of kind `session/message`: adds a message, or replaces the
/// content of one (D-0040). A message is an upsert by identifier.
///
/// A message with the identifier of a prompt of the queue is that prompt, whose
/// turn starts, so the update also takes it out of the queue (T-0021).
/// `PromptQueue::apply` does it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageUpdate {
	pub session: SessionIdentifier,

	/// The message that the update adds or changes.
	pub message: MessageIdentifier,

	pub role: MessageRole,

	/// The whole content of the message. Left out, the content stays as it
	/// was, or is empty for a new message.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content: Option<Vec<ContentBlock>>,
}

/// The update of kind `session/messageChunk`: a piece of a message that is
/// still streaming. It adds the message when it does not exist yet.
///
/// A chunk appends to the message. When the last block of the message has the
/// same type as the chunk, and both are text or thinking, the chunk's text
/// goes at the end of that block, and a thought takes the end time of the chunk.
/// Otherwise the chunk becomes a new block. `ContentBlock::append_to` does it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageChunk {
	pub session: SessionIdentifier,
	pub message: MessageIdentifier,
	pub role: MessageRole,
	pub content: ContentBlock,
}
