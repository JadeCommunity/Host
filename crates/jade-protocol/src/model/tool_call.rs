use crate::ContentBlock;
use crate::SessionIdentifier;
use crate::ToolCallIdentifier;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// What a tool call does, so that a client can pick an icon for it. ACP
	/// calls it the kind of a tool call, and the member `kind` already names
	/// the kind of an update.
	pub enum ToolCallCategory {
		/// Reads files or data.
		Read = "read",

		/// Changes files.
		Edit = "edit",

		/// Removes files.
		Delete = "delete",

		/// Moves or renames files.
		Move = "move",

		/// Searches files or the web.
		Search = "search",

		/// Runs a command.
		Execute = "execute",

		/// Reasons inside the agent.
		Think = "think",

		/// Fetches something from the network.
		Fetch = "fetch",

		/// Only runs other tools, as a script that calls them. Each of them is a
		/// tool call of its own, whose `parent` is this one (T-0181).
		RunTools = "runTools",

		/// Anything else.
		Other = "other",
	}
}

open_enum! {
	/// How far a tool call got.
	pub enum ToolCallStatus {
		/// The tool call waits to run, or waits for a permission.
		Pending = "pending",

		/// The tool call runs.
		Running = "running",

		/// The tool call finished.
		Completed = "completed",

		/// The tool call failed.
		Failed = "failed",

		/// The tool call was cancelled, or the person refused it.
		Cancelled = "cancelled",
	}
}

/// The command that a tool call runs, as the agent gave it to the shell, and what
/// the agent says about it (T-0201).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallCommand {
	/// Every line of the command.
	pub text: String,

	/// What the agent says that the command does, as plain text. Nothing checked
	/// it. Left out when the agent says nothing.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	/// How many characters are missing at the end of `text`, because the command
	/// is longer than what a tool call carries. Left out when it is whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,
}

/// A tool call of a session's transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
	pub identifier: ToolCallIdentifier,

	/// The tool call that this one runs in, such as a script that calls tools or
	/// a call that started another agent (T-0181). Left out for a tool that the
	/// agent of the session called itself.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent: Option<ToolCallIdentifier>,

	/// A short description of what the tool call does, for the person.
	pub title: String,

	/// The command that the tool call runs. Left out for a tool that runs none, and
	/// when the plugin does not say it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub command: Option<ToolCallCommand>,

	pub category: ToolCallCategory,
	pub status: ToolCallStatus,

	/// What the tool call produced, such as the output of a command.
	pub content: Vec<ContentBlock>,

	/// The paths of the files that the tool call reads or changes.
	pub locations: Vec<String>,

	/// The session that the tool call started (T-0200). Left out for any other tool
	/// call, and when the plugin does not say it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub started_session: Option<SessionIdentifier>,
}

/// The update of kind `session/toolCall`: adds a tool call, or changes one
/// (D-0040). The first update of an identifier adds the tool call.
///
/// A field left out stays as it was. On a new tool call it takes its default:
/// no parent, an empty title, no command, the category `other`, the status
/// `pending`, and no content or locations. A field given replaces the old value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallUpdate {
	pub session: SessionIdentifier,

	/// The tool call that the update adds or changes.
	pub tool_call: ToolCallIdentifier,

	/// The tool call that this one runs in, as in `ToolCall`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent: Option<ToolCallIdentifier>,

	/// What the tool call does. The host shortens a long one, which then ends with
	/// an ellipsis.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,

	/// The command that the tool call runs. The host shortens a long one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub command: Option<ToolCallCommand>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub category: Option<ToolCallCategory>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub status: Option<ToolCallStatus>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content: Option<Vec<ContentBlock>>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub locations: Option<Vec<String>>,

	/// The session that the tool call started, as in `ToolCall`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub started_session: Option<SessionIdentifier>,
}
