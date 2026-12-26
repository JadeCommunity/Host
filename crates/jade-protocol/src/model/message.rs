use crate::ContentBlock;
use crate::EndedTurn;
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

open_enum! {
	/// Why a session wrote to another one (T-0200).
	pub enum SenderPurpose {
		/// It started the other session, and says what that has to do.
		Brief = "brief",

		/// It tells or asks the other session something.
		Message = "message",

		/// A turn that the other session asked for ended, and this is the last
		/// message of it.
		Report = "report",
	}
}

/// The session that wrote a block of a message, in the place of the person
/// (T-0200).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageSender {
	pub session: SessionIdentifier,
	pub purpose: SenderPurpose,

	/// How the turn ended that a `report` is about: from the start of what the other
	/// session asked for to the end of the last turn of it, also when that waited for
	/// sessions of its own. Its cost is that of the session so far. The line of the
	/// host in the block says the same for the agent. Absent for another purpose, and
	/// from a host that is older than the member.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub turn: Option<EndedTurn>,
}

impl MessageSender {
	/// The sender of a brief or a message, which is about no turn.
	#[must_use]
	pub const fn new(session: SessionIdentifier, purpose: SenderPurpose) -> Self {
		return Self { session, purpose, turn: None };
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

	/// Who wrote a message of the role `user` when it was not the person: one
	/// sender for each block, in the same order (T-0200). Empty for a message of the
	/// person or of the agent.
	///
	/// Each of these blocks is a text for the agent. It starts with a line of the host
	/// about the sender. After an empty line comes what the session wrote, with `>`
	/// before each of its lines and a space after the `>` unless the line is empty, so
	/// that the agent takes none of them for a line of the host. A client that shows
	/// the text to the person takes these marks away. A block without a text of the
	/// session has the line alone.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub senders: Vec<MessageSender>,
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

	/// Who wrote a new message, as in `TranscriptMessage`. Those of a message do
	/// not change. An update with reports takes them out of the queue, because the
	/// agent gets them.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub senders: Vec<MessageSender>,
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
