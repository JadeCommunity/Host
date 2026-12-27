//! The reasons for which a method fails. Each one has a code of its own in
//! [`crate::error_code`], shared by every method that can fail for it, and
//! fields that the error's data carries.

use crate::AgentIdentifier;
use crate::AgentState;
use crate::ConfigurationOptionIdentifier;
use crate::HostSessions;
use crate::ImageIdentifier;
use crate::ImageMediaType;
use crate::MessageIdentifier;
use crate::PermissionOptionIdentifier;
use crate::PermissionRequestIdentifier;
use crate::PermissionRequestStatus;
use crate::PluginIdentifier;
use crate::ProjectIdentifier;
use crate::QuestionIdentifier;
use crate::QuestionStatus;
use crate::SessionIdentifier;
use crate::WorktreeProblem;
use crate::error_code;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

/// Sessions have work that ends with the host, so the host goes on (T-0158).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("{sessions}")]
pub struct SessionsWorking {
	pub sessions: HostSessions,
}

impl SessionsWorking {
	pub const CODE: i64 = error_code::SESSIONS_WORKING;
}

/// The host stops, so it did not take a request that starts a turn or an agent
/// (T-0158). The next host takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the host stops, and did not take the request")]
pub struct HostStopping {}

impl HostStopping {
	pub const CODE: i64 = error_code::HOST_STOPPING;
}

/// No session of the index has the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("there is no session {session}")]
pub struct SessionNotFound {
	pub session: SessionIdentifier,
}

impl SessionNotFound {
	pub const CODE: i64 = error_code::SESSION_NOT_FOUND;
}

/// The session is not open, so no agent runs it. A client opens it first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} is not open")]
pub struct SessionNotOpen {
	pub session: SessionIdentifier,
}

impl SessionNotOpen {
	pub const CODE: i64 = error_code::SESSION_NOT_OPEN;
}

/// A turn runs in the session. Only a host from before the prompt queue refuses
/// a prompt for it (D-0086). A later one keeps the prompt in the queue (T-0021).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("a turn is running in the session {session}")]
pub struct TurnRunning {
	pub session: SessionIdentifier,
}

impl TurnRunning {
	pub const CODE: i64 = error_code::TURN_RUNNING;
}

/// No project has the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("there is no project {project}")]
pub struct ProjectNotFound {
	pub project: ProjectIdentifier,
}

impl ProjectNotFound {
	pub const CODE: i64 = error_code::PROJECT_NOT_FOUND;
}

/// The folder of the project no longer exists, so no session starts in it
/// (T-0024).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the folder {folder} of the project {project} no longer exists")]
pub struct ProjectFolderMissing {
	pub project: ProjectIdentifier,
	pub folder: String,
}

impl ProjectFolderMissing {
	pub const CODE: i64 = error_code::PROJECT_FOLDER_MISSING;
}

/// The path does not name a folder on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("{folder} is not a folder on the host")]
pub struct FolderNotFound {
	pub folder: String,
}

impl FolderNotFound {
	pub const CODE: i64 = error_code::FOLDER_NOT_FOUND;
}

/// A name was empty, or only white space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the name is empty")]
pub struct NameEmpty {}

impl NameEmpty {
	pub const CODE: i64 = error_code::NAME_EMPTY;
}

/// The name of an icon or of a color has other characters than lowercase
/// letters, digits and hyphens, or too many, or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error(
	"the name of an icon or a color has from 1 to {} lowercase letters, digits and hyphens",
	crate::MARK_NAME_LIMIT
)]
pub struct MarkNameInvalid {}

impl MarkNameInvalid {
	pub const CODE: i64 = error_code::MARK_NAME_INVALID;
}

/// A command of a project is too long, or has a zero byte, which no argument can hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("a command of a project has at most {} bytes, and no zero byte", crate::PROJECT_COMMAND_LIMIT)]
pub struct CommandInvalid {}

impl CommandInvalid {
	pub const CODE: i64 = error_code::COMMAND_INVALID;
}

/// A new session cannot have a worktree that a client chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session cannot have the worktree for {folder}: {problem}")]
pub struct WorktreeNotPossible {
	/// The `repository` or the `folder` of the choice, as the client wrote it. Empty for a
	/// choice that the host does not know.
	pub folder: String,

	pub problem: WorktreeProblem,
}

impl WorktreeNotPossible {
	pub const CODE: i64 = error_code::WORKTREE_NOT_POSSIBLE;
}

/// The session has no worktree in the folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} has no worktree in {folder}")]
pub struct WorktreeNotFound {
	pub session: SessionIdentifier,
	pub folder: String,
}

impl WorktreeNotFound {
	pub const CODE: i64 = error_code::WORKTREE_NOT_FOUND;
}

/// No plugin declares an agent with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("there is no agent {agent}")]
pub struct AgentNotFound {
	pub agent: AgentIdentifier,
}

impl AgentNotFound {
	pub const CODE: i64 = error_code::AGENT_NOT_FOUND;
}

/// The agent cannot start a session in its state: it is missing, needs a
/// sign-in, or has a version its plugin does not support (T-0013).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the agent {agent} cannot start a session, because its state is {state}")]
pub struct AgentNotReady {
	pub agent: AgentIdentifier,
	pub state: AgentState,

	/// What the person can do about it, as the agent's list gives it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub hint: Option<String>,
}

impl AgentNotReady {
	pub const CODE: i64 = error_code::AGENT_NOT_READY;
}

/// The agent's list of models does not have the model, or the model does not
/// have the effort (T-0078). The list is empty until the host has listed the
/// agent's models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the agent {agent} does not offer the model {model} with the effort {effort:?}")]
pub struct ModelNotOffered {
	pub agent: AgentIdentifier,
	pub model: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub effort: Option<String>,
}

impl ModelNotOffered {
	pub const CODE: i64 = error_code::MODEL_NOT_OFFERED;
}

/// The session does not run with the effort that a person picked with a model
/// (T-0237): the model does not have it, the agent refused it, or it said nothing
/// in time. A model that the agent took stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} does not run with the effort {effort} of the model {model}")]
pub struct EffortNotSet {
	pub session: SessionIdentifier,
	pub model: String,
	pub effort: String,
}

impl EffortNotSet {
	pub const CODE: i64 = error_code::EFFORT_NOT_SET;
}

/// The agent's list of modes does not have the mode (T-0152). The list is empty
/// for an agent without modes, and until the host has listed what the agent
/// offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the agent {agent} does not offer the mode {mode}")]
pub struct ModeNotOffered {
	pub agent: AgentIdentifier,
	pub mode: String,
}

impl ModeNotOffered {
	pub const CODE: i64 = error_code::MODE_NOT_OFFERED;
}

/// The model of the session takes no images, or its agent does not say that it
/// does, as before it said on which model the session runs (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the agent {agent} does not take images{}", on_model(.model.as_deref()))]
pub struct ImagesNotTaken {
	pub agent: AgentIdentifier,

	/// The `value` of the model that the session runs on, when the host knows it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub model: Option<String>,
}

impl ImagesNotTaken {
	pub const CODE: i64 = error_code::IMAGES_NOT_TAKEN;
}

fn on_model(model: Option<&str>) -> String {
	return model.map_or_else(String::new, |model| return format!(" on the model {model}"));
}

/// The model of the session takes images, and none of this media type (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the agent does not take images of the type {media_type}")]
pub struct ImageTypeNotTaken {
	/// The place of the image among the blocks of the prompt, from 0.
	pub position: usize,

	pub media_type: ImageMediaType,

	/// The media types that the model takes.
	pub media_types: Vec<ImageMediaType>,
}

impl ImageTypeNotTaken {
	pub const CODE: i64 = error_code::IMAGE_TYPE_NOT_TAKEN;
}

/// An image has more bytes than the host takes (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("an image has {length} bytes, and at most {maximum} fit")]
pub struct ImageTooLarge {
	/// The place of the image among the blocks of the prompt, from 0.
	pub position: usize,

	/// How many bytes the image has, without base64.
	pub length: usize,

	/// How many it can have.
	pub maximum: usize,
}

impl ImageTooLarge {
	pub const CODE: i64 = error_code::IMAGE_TOO_LARGE;
}

/// The bytes of an image are not an image of its media type. The file is
/// damaged or of another type, or the data is not base64 (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the bytes of an image are not of the type {media_type}")]
pub struct ImageInvalid {
	/// The place of the image among the blocks of the prompt, from 0.
	pub position: usize,

	/// The type that the client gave.
	pub media_type: ImageMediaType,
}

impl ImageInvalid {
	pub const CODE: i64 = error_code::IMAGE_INVALID;
}

/// A prompt mentions a path that is neither in the folder of its session nor in a
/// worktree of a repository there (T-0168).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("{path} is outside of the folder of the session and of the worktrees of its repositories")]
pub struct MentionOutside {
	pub path: String,
}

impl MentionOutside {
	pub const CODE: i64 = error_code::MENTION_OUTSIDE;
}

/// The text of a prompt does not have a mention where the prompt says, as
/// [`mention_text`](crate::mention_text) writes it, so the agent would read something
/// else than the person sees. Only a client with a fault sends that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the text does not mention {path} where the prompt says")]
pub struct MentionInvalid {
	pub path: String,
}

impl MentionInvalid {
	pub const CODE: i64 = error_code::MENTION_INVALID;
}

/// The blocks of a prompt are too long together, although each image can be
/// short enough (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the prompt has {length} bytes as JSON, and at most {maximum} fit")]
pub struct PromptTooLarge {
	/// How many bytes the JSON of the prompt has, with its images in base64.
	pub length: usize,

	/// How many it can have.
	pub maximum: usize,
}

impl PromptTooLarge {
	pub const CODE: i64 = error_code::PROMPT_TOO_LARGE;
}

/// The session has no image with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} has no image {image}")]
pub struct ImageNotFound {
	pub session: SessionIdentifier,
	pub image: ImageIdentifier,
}

impl ImageNotFound {
	pub const CODE: i64 = error_code::IMAGE_NOT_FOUND;
}

/// The queue of the session does not have the prompt. Its turn started, or
/// somebody removed it, or it never waited (T-0021).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the prompt {message} does not wait in the queue of the session {session}")]
pub struct QueuedPromptNotFound {
	pub session: SessionIdentifier,
	pub message: MessageIdentifier,
}

impl QueuedPromptNotFound {
	pub const CODE: i64 = error_code::QUEUED_PROMPT_NOT_FOUND;
}

/// The queue of the session takes no more prompts. The person can send this one
/// when a prompt left the queue (T-0021).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the queue of the session {session} is full, with {maximum} prompts")]
pub struct QueueFull {
	pub session: SessionIdentifier,

	/// How many prompts can wait.
	pub maximum: usize,
}

impl QueueFull {
	pub const CODE: i64 = error_code::QUEUE_FULL;
}

/// The session has no configuration option with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} has no configuration option {option}")]
pub struct ConfigurationOptionNotFound {
	pub session: SessionIdentifier,
	pub option: ConfigurationOptionIdentifier,
}

impl ConfigurationOptionNotFound {
	pub const CODE: i64 = error_code::CONFIGURATION_OPTION_NOT_FOUND;
}

/// The value does not fit the configuration option: its type differs from the
/// option's control, or it is not one of the option's choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the value does not fit the configuration option {option} of the session {session}")]
pub struct ConfigurationOptionValueInvalid {
	pub session: SessionIdentifier,
	pub option: ConfigurationOptionIdentifier,
}

impl ConfigurationOptionValueInvalid {
	pub const CODE: i64 = error_code::CONFIGURATION_OPTION_VALUE_INVALID;
}

/// The session has no permission request with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} has no permission request {request}")]
pub struct PermissionRequestNotFound {
	pub session: SessionIdentifier,
	pub request: PermissionRequestIdentifier,
}

impl PermissionRequestNotFound {
	pub const CODE: i64 = error_code::PERMISSION_REQUEST_NOT_FOUND;
}

/// The permission request no longer waits for an answer: someone answered it
/// first, or it was cancelled (T-0012).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the permission request {request} of the session {session} is {status}")]
pub struct PermissionRequestNotPending {
	pub session: SessionIdentifier,
	pub request: PermissionRequestIdentifier,
	pub status: PermissionRequestStatus,
}

impl PermissionRequestNotPending {
	pub const CODE: i64 = error_code::PERMISSION_REQUEST_NOT_PENDING;
}

/// The permission request has no option with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the permission request {request} of the session {session} has no option {option}")]
pub struct PermissionOptionNotFound {
	pub session: SessionIdentifier,
	pub request: PermissionRequestIdentifier,
	pub option: PermissionOptionIdentifier,
}

impl PermissionOptionNotFound {
	pub const CODE: i64 = error_code::PERMISSION_OPTION_NOT_FOUND;
}

/// The session has no question with the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} has no question {question}")]
pub struct QuestionNotFound {
	pub session: SessionIdentifier,
	pub question: QuestionIdentifier,
}

impl QuestionNotFound {
	pub const CODE: i64 = error_code::QUESTION_NOT_FOUND;
}

/// The question no longer waits for an answer: someone answered it first, or
/// it was cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the question {question} of the session {session} is {status}")]
pub struct QuestionNotPending {
	pub session: SessionIdentifier,
	pub question: QuestionIdentifier,
	pub status: QuestionStatus,
}

impl QuestionNotPending {
	pub const CODE: i64 = error_code::QUESTION_NOT_PENDING;
}

/// The answer does not fit the question.
///
/// Its type differs from the question's input, or a choice names options that
/// the question does not have, has a text that the question does not take or
/// that is blank, or answers nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the answer does not fit the question {question} of the session {session}")]
pub struct AnswerInvalid {
	pub session: SessionIdentifier,
	pub question: QuestionIdentifier,
}

impl AnswerInvalid {
	pub const CODE: i64 = error_code::ANSWER_INVALID;
}

/// No loaded plugin has the identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("there is no plugin {plugin}")]
pub struct PluginNotFound {
	pub plugin: PluginIdentifier,
}

impl PluginNotFound {
	pub const CODE: i64 = error_code::PLUGIN_NOT_FOUND;
}

/// The plugin has no view of the kind, or it is off or did not load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the plugin {plugin} has no such view now")]
pub struct ViewNotFound {
	pub plugin: PluginIdentifier,
}

impl ViewNotFound {
	pub const CODE: i64 = error_code::VIEW_NOT_FOUND;
}

/// The plugin of a view did not give what a client asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the plugin {plugin} could not answer: {problem}")]
pub struct ViewFailed {
	pub plugin: PluginIdentifier,

	/// What went wrong, for the person.
	pub problem: String,
}

impl ViewFailed {
	pub const CODE: i64 = error_code::VIEW_FAILED;
}

/// The plugin has no setting with the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the plugin {plugin} has no setting {key}")]
pub struct SettingNotFound {
	pub plugin: PluginIdentifier,
	pub key: String,
}

impl SettingNotFound {
	pub const CODE: i64 = error_code::SETTING_NOT_FOUND;
}

/// The configuration file sets the setting. The file wins, so a client cannot
/// change the setting (D-0085).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the configuration file sets {key} of the plugin {plugin}, so it cannot be changed here")]
pub struct SettingSetInFile {
	pub plugin: PluginIdentifier,
	pub key: String,
}

impl SettingSetInFile {
	pub const CODE: i64 = error_code::SETTING_SET_IN_FILE;
}

/// The value does not fit the setting: its type differs from the setting's
/// control, or the setting does not allow it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the value does not fit the setting {key} of the plugin {plugin}: {problem}")]
pub struct SettingValueInvalid {
	pub plugin: PluginIdentifier,
	pub key: String,

	/// What is wrong with the value, for the person. The member `reason` of
	/// the error's data names the reason itself.
	pub problem: String,
}

impl SettingValueInvalid {
	pub const CODE: i64 = error_code::SETTING_VALUE_INVALID;
}

/// No agent that runs has the secret, as after its session closed (T-0200), or the
/// person deleted the session of that agent. The error does not repeat the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session of this agent is closed or deleted, so it can do nothing with others")]
pub struct CallerNotFound {}

impl CallerNotFound {
	pub const CODE: i64 = error_code::CALLER_NOT_FOUND;
}

/// Too many sessions under the one of the person have not finished, at all levels
/// together.
///
/// Those that wait for others count, so a tree of sessions that start others without
/// an end stops here. No use that is meant comes near it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error(
	"{maximum} sessions that agents started here have not finished, and no more can start. Do the work yourself, or end your turn and say what is left"
)]
pub struct UnfinishedLimitReached {
	pub maximum: u64,
}

impl UnfinishedLimitReached {
	pub const CODE: i64 = error_code::UNFINISHED_LIMIT_REACHED;
}

/// As many started sessions have a turn as the host lets work at once (D-0160).
/// Those that wait for the person do not count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("{maximum} started sessions work already, and this host lets no more work at once")]
pub struct StartedLimitReached {
	pub maximum: u64,
}

impl StartedLimitReached {
	pub const CODE: i64 = error_code::STARTED_LIMIT_REACHED;
}

/// The host made the session, and its agent did not start. The session is
/// settled, and shows the same problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("the session {session} did not start: {problem}")]
pub struct SessionStartFailed {
	pub session: SessionIdentifier,

	/// What went wrong.
	pub problem: String,
}

impl SessionStartFailed {
	pub const CODE: i64 = error_code::SESSION_START_FAILED;
}

/// The caller started no session with the identifier, whether or not there is
/// one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("you started no session {session}")]
pub struct SessionNotStartedByCaller {
	pub session: SessionIdentifier,
}

impl SessionNotStartedByCaller {
	pub const CODE: i64 = error_code::SESSION_NOT_STARTED_BY_CALLER;
}

/// No session started the one of the caller, or the person settled or deleted that
/// one, so nobody reads the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("there is no session that takes the message: none started this one, or the person settled or deleted it")]
pub struct ParentUnavailable {}

impl ParentUnavailable {
	pub const CODE: i64 = error_code::PARENT_UNAVAILABLE;
}

/// The person or a session above stopped the turn of the caller, so its agent gives
/// no more work to others before its next turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "camelCase")]
#[error("your turn was stopped, so it starts no session and sends no message any more")]
pub struct TurnStopped {}

impl TurnStopped {
	pub const CODE: i64 = error_code::TURN_STOPPED;
}
