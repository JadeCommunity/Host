use crate::ConfigurationOption;
use crate::Diff;
use crate::PermissionRequest;
use crate::Plan;
use crate::PromptQueue;
use crate::Question;
use crate::Session;
use crate::SlashCommand;
use crate::ToolCall;
use crate::TranscriptMessage;
use crate::Turn;
use crate::TurnTimes;
use crate::Usage;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_union! {
	/// One entry of a session's transcript.
	#[derive(Eq)]
	pub enum TranscriptEntry(tag = "type") {
		/// A message.
		Message(TranscriptMessage) = "message",

		/// A tool call.
		ToolCall(ToolCall) = "toolCall",

		/// A diff.
		Diff(Diff) = "diff",
	}
}

/// The update of kind `session/snapshot`: the whole state of a session, which
/// replaces what the client had (D-0041, D-0083).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
	/// The session as the index has it.
	pub details: Session,

	/// The messages, tool calls and diffs, in the order each first appeared.
	pub transcript: Vec<TranscriptEntry>,

	pub plan: Plan,
	pub configuration_options: Vec<ConfigurationOption>,
	pub slash_commands: Vec<SlashCommand>,
	pub usage: Usage,
	pub turn: Turn,

	/// When each turn ran, oldest first. The last one is the turn that runs or
	/// the one that ended last.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub turn_times: Vec<TurnTimes>,

	/// The permission requests that wait for an answer.
	pub permission_requests: Vec<PermissionRequest>,

	/// The questions that wait for an answer.
	pub questions: Vec<Question>,

	/// The prompts and reports that wait for the turn to end. Absent, none does
	/// (T-0021).
	#[serde(default, skip_serializing_if = "PromptQueue::is_default")]
	pub queue: PromptQueue,
}
