use super::Empty;
use super::Method;
use super::NoError;
use super::error::method_error;
use crate::AgentIdentifier;
use crate::ConfigurationOptionIdentifier;
use crate::ConfigurationOptionValue;
use crate::ImageIdentifier;
use crate::MessageIdentifier;
use crate::ProjectIdentifier;
use crate::PromptContent;
use crate::PromptImage;
use crate::Session;
use crate::SessionIdentifier;
use crate::WorktreeChoice;
use crate::WorktreeOutput;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The parameters of the methods that name only a session: `session/open`,
/// `session/close`, `session/cancel`, `session/cancel_started`,
/// `session/settle`, `session/bring_back` and `session/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionParameters {
	pub session: SessionIdentifier,
}

/// `session/list`: the sessions of the index, with their state (T-0011).
#[derive(Debug, Clone, Copy)]
pub struct SessionList;

impl Method for SessionList {
	const NAME: &'static str = "session/list";
	const CHANGES_STATE: bool = false;

	type Parameters = Empty;
	type Result = SessionListResult;
	type Error = NoError;
}

/// The result of `session/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionListResult {
	pub sessions: Vec<Session>,

	/// The sequence number of the topic `index` that the list reflects.
	pub sequence: u64,
}

/// `session/create`: starts a session of an agent, in a project or without
/// one, and returns it once it is in the index (T-0010, T-0011).
///
/// The session starts on the model and in the permission mode that the person
/// picked, when the parameters name them (D-0101, D-0142).
///
/// With a worktree to make, it returns before that begins. The session shows how far each
/// one is, a prompt waits for all of them, and `session/cancel` stops the command that
/// runs (T-0248).
#[derive(Debug, Clone, Copy)]
pub struct SessionCreate;

impl Method for SessionCreate {
	const NAME: &'static str = "session/create";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionCreateParameters;
	type Result = Session;
	type Error = SessionCreateError;
}

/// The parameters of `session/create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateParameters {
	/// The project whose folder the agent runs in. Left out, the session has
	/// no project: the agent runs in a new empty folder on the host, which no
	/// other session uses (D-0143). The host never deletes that folder.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub project: Option<ProjectIdentifier>,

	pub agent: AgentIdentifier,

	/// The model that the session starts on, one of the models of the agent's
	/// list (T-0078). Without it, the agent starts on its default model.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub model: Option<ModelChoice>,

	/// The permission mode that the session starts in, from its first turn on:
	/// the `value` of one of the modes of the agent's list (T-0152). Without it,
	/// the agent starts in the mode that its own settings name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mode: Option<String>,

	/// The worktrees in which the session works, at most one of each repository of its
	/// project. Empty, it works in the folder of the project.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub worktrees: Vec<WorktreeChoice>,
}

/// A model that the person picked for a new session, from the models of the
/// agent's list (D-0101).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
	/// The `value` of one of the agent's models.
	pub model: String,

	/// The `value` of one of the model's efforts. Without it, the agent starts
	/// on its default effort.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub effort: Option<String>,
}

method_error! {
	/// The errors of `session/create`.
	pub enum SessionCreateError {
		ProjectNotFound,
		ProjectFolderMissing,
		AgentNotFound,
		AgentNotReady,
		ModelNotOffered,
		ModeNotOffered,
		WorktreeNotPossible,
		HostStopping,
	}
}

/// `session/open`: returns a session of the index. The transcript comes
/// through the topic of the session, from the host's cache, and no agent
/// starts: the first prompt starts it (T-0010, T-0011).
#[derive(Debug, Clone, Copy)]
pub struct SessionOpen;

impl Method for SessionOpen {
	const NAME: &'static str = "session/open";
	const CHANGES_STATE: bool = false;

	type Parameters = SessionParameters;
	type Result = Session;
	type Error = SessionOpenError;
}

method_error! {
	/// The errors of `session/open`.
	pub enum SessionOpenError {
		SessionNotFound,
		ProjectFolderMissing,
		AgentNotReady,
	}
}

/// `session/close`: ends the agent process of a session. The session stays
/// in the index (T-0010, T-0011).
#[derive(Debug, Clone, Copy)]
pub struct SessionClose;

impl Method for SessionClose {
	const NAME: &'static str = "session/close";
	const CHANGES_STATE: bool = false;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = SessionCloseError;
}

method_error! {
	/// The errors of `session/close`.
	pub enum SessionCloseError {
		SessionNotFound,
	}
}

/// `session/prompt`: sends a prompt to the agent of a session, which starts
/// first when none runs it (T-0010, T-0011).
///
/// The response comes when the host has added the prompt to the transcript.
/// The turn runs after it, and its updates come through the topic of the
/// session.
///
/// While a turn runs, the prompt waits in the queue of the session instead
/// (T-0021), and the methods `queue/` change it there. Without a turn it goes at
/// once, also when other prompts wait in a paused queue.
#[derive(Debug, Clone, Copy)]
pub struct SessionPrompt;

impl Method for SessionPrompt {
	const NAME: &'static str = "session/prompt";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionPromptParameters;
	type Result = SessionPromptResult;
	type Error = SessionPromptError;
}

/// The parameters of `session/prompt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParameters {
	pub session: SessionIdentifier,

	/// The blocks of the prompt, in the order of the person. An image needs no
	/// text beside it.
	///
	/// The host refuses the whole prompt when it cannot take one of its images or
	/// one of its mentions, and then neither the transcript nor the agent gets any
	/// of it (T-0022).
	pub prompt: Vec<PromptContent>,
}

/// The result of `session/prompt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptResult {
	/// The message of the transcript that holds the prompt. A prompt that waits
	/// gets this message when its turn starts, and the queue names it so until
	/// then.
	pub message: MessageIdentifier,

	/// Whether the prompt waits in the queue, because a turn runs.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub queued: bool,
}

method_error! {
	/// The errors of `session/prompt`.
	pub enum SessionPromptError {
		SessionNotFound,
		SessionNotOpen,
		TurnRunning,
		ProjectFolderMissing,
		AgentNotReady,
		HostStopping,
		ImagesNotTaken,
		ImageTypeNotTaken,
		ImageTooLarge,
		ImageInvalid,
		MentionOutside,
		MentionInvalid,
		PromptTooLarge,
		QueueFull,
	}
}

/// `session/read_worktree_output`: what the command of a worktree of a session printed,
/// so far or at its last run (T-0248).
#[derive(Debug, Clone, Copy)]
pub struct SessionReadWorktreeOutput;

impl Method for SessionReadWorktreeOutput {
	const NAME: &'static str = "session/read_worktree_output";
	const CHANGES_STATE: bool = false;

	type Parameters = SessionReadWorktreeOutputParameters;
	type Result = WorktreeOutput;
	type Error = SessionReadWorktreeOutputError;
}

/// The parameters of `session/read_worktree_output`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionReadWorktreeOutputParameters {
	pub session: SessionIdentifier,

	/// The `folder` of one of the worktrees of the session.
	pub folder: String,
}

method_error! {
	/// The errors of `session/read_worktree_output`.
	pub enum SessionReadWorktreeOutputError {
		SessionNotFound,
		WorktreeNotFound,
	}
}

/// `session/read_image`: the bytes of an image of the transcript or of the
/// queue, which hold only its identifier, its type and its size (T-0022).
///
/// The host keeps an image of the transcript for as long as its session, and one
/// of the queue until its prompt is removed.
#[derive(Debug, Clone, Copy)]
pub struct SessionReadImage;

impl Method for SessionReadImage {
	const NAME: &'static str = "session/read_image";
	const CHANGES_STATE: bool = false;

	type Parameters = SessionReadImageParameters;
	type Result = PromptImage;
	type Error = SessionReadImageError;
}

/// The parameters of `session/read_image`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionReadImageParameters {
	pub session: SessionIdentifier,

	/// The image, as a block of a message names it.
	pub image: ImageIdentifier,
}

method_error! {
	/// The errors of `session/read_image`.
	pub enum SessionReadImageError {
		SessionNotFound,
		ImageNotFound,
	}
}

/// `session/cancel`: cancels the running turn of a session. The turn ends
/// with the stop reason `cancelled`, through the topic of the session. With no
/// turn running, it does nothing (T-0010).
///
/// The queue of the session pauses with the turn (T-0021).
#[derive(Debug, Clone, Copy)]
pub struct SessionCancel;

impl Method for SessionCancel {
	const NAME: &'static str = "session/cancel";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = SessionCancelError;
}

method_error! {
	/// The errors of `session/cancel`.
	pub enum SessionCancelError {
		SessionNotFound,
		SessionNotOpen,
	}
}

/// `session/cancel_started`: cancels the running turn of every session under this
/// one, at every level (T-0200).
///
/// Those are the sessions that its agent started, and the ones that they started. The
/// turn of this session goes on, as theirs do after `session/cancel` of this one.
///
/// The turns end as after `session/cancel`. The queue of this session and of each
/// one under it pauses when it waits for a report, so that no report of a turn that
/// the person stopped wakes its agent. A session that started none, or none that
/// works, stays as it is.
#[derive(Debug, Clone, Copy)]
pub struct SessionCancelStarted;

impl Method for SessionCancelStarted {
	const NAME: &'static str = "session/cancel_started";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = SessionCancelStartedError;
}

method_error! {
	/// The errors of `session/cancel_started`.
	pub enum SessionCancelStartedError {
		SessionNotFound,
	}
}

/// `session/set_config_option`: changes a configuration option of a session
/// (T-0010). The new list comes through the topic of the session.
///
/// When no agent runs the session, its agent starts first, as for
/// `session/prompt` (T-0061).
#[derive(Debug, Clone, Copy)]
pub struct SessionSetConfigurationOption;

impl Method for SessionSetConfigurationOption {
	const NAME: &'static str = "session/set_config_option";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionSetConfigurationOptionParameters;
	type Result = ();
	type Error = SessionSetConfigurationOptionError;
}

/// The parameters of `session/set_config_option`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetConfigurationOptionParameters {
	pub session: SessionIdentifier,
	pub option: ConfigurationOptionIdentifier,
	pub value: ConfigurationOptionValue,

	/// The effort for the model that the request picks: the `value` of one of
	/// the efforts of that model in the list of the agent (T-0237). Only with an
	/// option of the category `model`.
	///
	/// The host sets it once the agent runs on the model, and answers then. A
	/// prompt that comes meanwhile waits for it. A host from before T-0237
	/// ignores it, and sets the model alone.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub effort: Option<String>,
}

method_error! {
	/// The errors of `session/set_config_option`.
	pub enum SessionSetConfigurationOptionError {
		SessionNotFound,
		SessionNotOpen,
		ConfigurationOptionNotFound,
		ConfigurationOptionValueInvalid,
		EffortNotSet,
		ProjectFolderMissing,
		AgentNotReady,
		HostStopping,
	}
}

/// `session/settle`: marks a session as settled in the index (D-0069,
/// T-0011).
///
/// While a turn runs, the session settles when the turn ends, and
/// `settlesAfterTurn` says so until then. `session/bring_back` undoes both.
///
/// A queue that goes on runs first. One that is paused, or pauses, stays in the
/// settled session as it is (T-0021).
///
/// The agent process of a settled session ends, and the next prompt starts it
/// again (T-0200).
///
/// A session whose agent started others waits until none of them works, and they
/// settle with it.
#[derive(Debug, Clone, Copy)]
pub struct SessionSettle;

impl Method for SessionSettle {
	const NAME: &'static str = "session/settle";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = SessionSettleError;
}

method_error! {
	/// The errors of `session/settle`.
	pub enum SessionSettleError {
		SessionNotFound,
	}
}

/// `session/bring_back`: makes a settled session active again, without a
/// prompt and without starting its agent (T-0146).
///
/// A session that settles when its turn ends stays active instead. On any other
/// session it changes nothing.
#[derive(Debug, Clone, Copy)]
pub struct SessionBringBack;

impl Method for SessionBringBack {
	const NAME: &'static str = "session/bring_back";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = SessionBringBackError;
}

method_error! {
	/// The errors of `session/bring_back`.
	pub enum SessionBringBackError {
		SessionNotFound,
	}
}

/// `session/delete`: removes a session from Jade, after the person confirmed
/// it.
///
/// When the agent's plugin cannot delete from the agent's history, the host
/// settles the session instead and says so (D-0041, T-0011). The prompts of its
/// queue are removed either way, and none of them runs (T-0021).
///
/// The sessions that its agent started settle too, each one when its turn ends
/// (T-0200). A client says how many still work before the person confirms.
#[derive(Debug, Clone, Copy)]
pub struct SessionDelete;

impl Method for SessionDelete {
	const NAME: &'static str = "session/delete";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = SessionDeleteResult;
	type Error = SessionDeleteError;
}

open_enum! {
	/// What `session/delete` did.
	pub enum SessionDeleteOutcome {
		/// The session is gone from Jade and from the agent's history.
		Deleted = "deleted",

		/// The agent keeps its history, so the host settled the session
		/// instead.
		Settled = "settled",
	}
}

/// The result of `session/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionDeleteResult {
	pub outcome: SessionDeleteOutcome,
}

method_error! {
	/// The errors of `session/delete`.
	pub enum SessionDeleteError {
		SessionNotFound,
	}
}
