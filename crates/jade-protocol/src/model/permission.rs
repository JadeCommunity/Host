use crate::Answerer;
use crate::PermissionOptionIdentifier;
use crate::PermissionRequestIdentifier;
use crate::SessionIdentifier;
use crate::ToolCallIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// What choosing an option of a permission request does.
	pub enum PermissionOptionKind {
		/// Allows this once.
		AllowOnce = "allowOnce",

		/// Allows this and the same action from now on.
		AllowAlways = "allowAlways",

		/// Refuses this once.
		RejectOnce = "rejectOnce",

		/// Refuses this and the same action from now on.
		RejectAlways = "rejectAlways",
	}
}

/// One answer that a permission request offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
	pub identifier: PermissionOptionIdentifier,

	/// The label of the option, for the person.
	pub name: String,

	pub kind: PermissionOptionKind,

	/// How many characters are missing at the end of the name, because it is
	/// longer than what an option carries. The name then ends with an ellipsis.
	/// Left out when it is whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,
}

open_enum! {
	/// Where a permission request is.
	pub enum PermissionRequestStatus {
		/// The request waits for an answer.
		Pending = "pending",

		/// A person answered. The first answer wins (D-0028).
		Answered = "answered",

		/// The turn was cancelled or ended before anyone answered.
		Cancelled = "cancelled",
	}
}

open_enum! {
	/// How much of a file a proposed change sets.
	pub enum ChangeScope {
		/// The change is in one place of the file, and the rest stays.
		OnePlace = "onePlace",

		/// The new text takes the place of the old one wherever the file has it.
		EveryPlace = "everyPlace",

		/// The new text becomes the whole file. It replaces what a file at that
		/// path holds, and otherwise makes the file.
		WholeFile = "wholeFile",
	}
}

/// A change of a file that an agent wants to make. Nothing changed yet, and
/// nothing does when the person refuses, so it is no `Diff` of the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposedChange {
	/// The path of the file.
	pub path: String,

	/// The text that the new one takes the place of. It is empty for a change
	/// that only adds. Left out when the agent does not say what the file holds
	/// there, so a client must not show the change as one that removes nothing.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub old_text: Option<String>,

	/// The text that the file has there after the change.
	pub new_text: String,

	/// Where in the file the new text goes.
	pub scope: ChangeScope,

	/// How many characters are missing at the end of the two texts together,
	/// because the change is longer than what a request carries. Left out when
	/// the texts are whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,
}

/// A text that an agent wants the person to approve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposedText {
	pub text: String,

	/// How many characters are missing at the end of the text, because it is
	/// longer than what a request carries. Left out when the text is whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,
}

open_union! {
	/// Something that the person allows with a permission request. A client that
	/// does not know its type tells the person that it cannot show all of the
	/// request.
	#[derive(Eq)]
	pub enum PermissionContent(tag = "type") {
		/// A change of a file.
		Change(ProposedChange) = "change",

		/// The plan that the agent wants to carry out, in Markdown.
		Plan(ProposedText) = "plan",

		/// The arguments of the tool call, as JSON that a person can read. Only
		/// those that the rest of the request does not show, when it shows some.
		Arguments(ProposedText) = "arguments",
	}
}

/// An agent's request for the person's permission, such as to run a command
/// (D-0028). A plugin never answers one itself (D-0034).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
	pub identifier: PermissionRequestIdentifier,

	/// The tool call that needs the permission, when there is one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_call: Option<ToolCallIdentifier>,

	/// What the agent asks for, for the person.
	pub title: String,

	/// What the agent says about the request, such as what a command does, as
	/// plain text. It is the word of the agent, and nothing checked it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,

	/// How many characters are missing at the end of the title and of the detail
	/// together, because they are longer than what a request carries. A text that
	/// misses some ends with an ellipsis. Left out when both are whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,

	/// What the person allows, as far as the title does not say it (T-0186).
	///
	/// The host shortens long texts, and each content says how much of it is
	/// missing. Only a request that waits has content: what happened after the
	/// answer is in the transcript, and a change that the person refused is
	/// nowhere.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub content: Vec<PermissionContent>,

	/// The answers on offer, in the agent's order.
	pub options: Vec<PermissionOption>,

	pub status: PermissionRequestStatus,

	/// The option that was chosen, once the request is answered.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub selected_option: Option<PermissionOptionIdentifier>,

	/// The client that answered, once the request is answered (D-0097).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answered_by: Option<Answerer>,
}

/// The update of kind `session/permissionRequest`: adds a permission request,
/// or replaces the one with the same identifier whole, as when it is answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequestUpdate {
	pub session: SessionIdentifier,

	/// The permission request that the update adds or replaces.
	pub request: PermissionRequestIdentifier,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_call: Option<ToolCallIdentifier>,

	pub title: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,

	/// How many characters the title and the detail lack, as in
	/// `PermissionRequest`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,

	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub content: Vec<PermissionContent>,

	pub options: Vec<PermissionOption>,
	pub status: PermissionRequestStatus,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub selected_option: Option<PermissionOptionIdentifier>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answered_by: Option<Answerer>,
}
