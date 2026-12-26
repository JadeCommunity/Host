//! What the agent of a session asks of the host through `jade mcp` (T-0200,
//! D-0160): starting other sessions, writing to them and reading them.
//!
//! Each request has the secret that the host gave to the process of the agent, by
//! which the host knows whose agent asks. It says who asks, and stops no program
//! that sets out to get around it (D-0048).

use super::Method;
use super::error::method_error;
use crate::Cost;
use crate::MessageRole;
use crate::QueuePause;
use crate::SessionIdentifier;
use crate::SessionState;
use crate::StopReason;
use crate::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::fmt;

/// The secret of the process of an agent, which it has for as long as it runs.
/// No log and no error shows it, so its debug text hides it too.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct SessionSecret(String);

impl SessionSecret {
	#[must_use]
	pub fn new(secret: impl Into<String>) -> Self {
		return Self(secret.into());
	}

	/// The secret itself, for the process that it belongs to.
	#[must_use]
	pub fn reveal(&self) -> &str {
		return &self.0;
	}
}

impl fmt::Debug for SessionSecret {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return formatter.write_str("SessionSecret(hidden)");
	}
}

/// The parameters of the methods that say only who asks: `agent_tool/introduce`
/// and `agent_tool/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolParameters {
	pub secret: SessionSecret,
}

/// `agent_tool/introduce`: which session the agent runs, so that `jade mcp` offers
/// it the tools that it can use.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolIntroduce;

impl Method for AgentToolIntroduce {
	const NAME: &'static str = "agent_tool/introduce";
	const CHANGES_STATE: bool = false;

	type Parameters = AgentToolParameters;
	type Result = AgentToolIntroduceResult;
	type Error = AgentToolIntroduceError;
}

/// The result of `agent_tool/introduce`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolIntroduceResult {
	/// The session whose agent asks.
	pub session: SessionIdentifier,

	/// The session that started it. Absent, a person did.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent: Option<SessionIdentifier>,
}

method_error! {
	/// The errors of `agent_tool/introduce`.
	pub enum AgentToolIntroduceError {
		CallerNotFound,
	}
}

/// `agent_tool/start`: starts a session of the same agent in the folder of the
/// caller, and gives it its brief as the first prompt.
///
/// Its report wakes the caller when it has finished: its turn ended, and it waits for
/// no session that it started itself.
///
/// The session gets the permission mode that the caller has now, so it never does
/// more without asking. It can start others, at any depth.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolStart;

impl Method for AgentToolStart {
	const NAME: &'static str = "agent_tool/start";
	const CHANGES_STATE: bool = true;

	type Parameters = AgentToolStartParameters;
	type Result = AgentToolStartResult;
	type Error = AgentToolStartError;
}

/// The parameters of `agent_tool/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolStartParameters {
	pub secret: SessionSecret,

	/// The title of the session, which stays. The person sees it in the list.
	pub title: String,

	/// What the session has to do.
	pub brief: String,

	/// The `value` of one of the models of the agent. Without it, the session gets
	/// the model that the caller has now.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub model: Option<String>,

	/// The `value` of one of the efforts of the model. Without it, the session gets
	/// the effort of the caller, when the model has it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub effort: Option<String>,
}

/// The result of `agent_tool/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolStartResult {
	pub session: SessionIdentifier,
}

method_error! {
	/// The errors of `agent_tool/start`.
	pub enum AgentToolStartError {
		CallerNotFound,
		UnfinishedLimitReached,
		TurnStopped,
		StartedLimitReached,
		NameEmpty,
		PromptTooLarge,
		ModelNotOffered,
		AgentNotReady,
		ProjectFolderMissing,
		SessionStartFailed,
		HostStopping,
	}
}

/// `agent_tool/message`: sends a text to a session that the caller started, or to
/// the one that started it.
///
/// A session that rests gets it at once, and one that works when its turn ends. A
/// parent whose queue is paused gets it when the person goes on with that.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolMessage;

impl Method for AgentToolMessage {
	const NAME: &'static str = "agent_tool/message";
	const CHANGES_STATE: bool = true;

	type Parameters = AgentToolMessageParameters;
	type Result = AgentToolMessageResult;
	type Error = AgentToolMessageError;
}

/// The parameters of `agent_tool/message`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolMessageParameters {
	pub secret: SessionSecret,

	/// A session that the caller started. Left out, the one that started the
	/// caller.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub session: Option<SessionIdentifier>,

	pub text: String,
}

/// The result of `agent_tool/message`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolMessageResult {
	/// Whether the text waits in the queue of the session, because a turn runs or
	/// the queue is paused.
	pub queued: bool,
}

method_error! {
	/// The errors of `agent_tool/message`.
	pub enum AgentToolMessageError {
		CallerNotFound,
		SessionNotStartedByCaller,
		ParentUnavailable,
		TurnStopped,
		StartedLimitReached,
		PromptTooLarge,
		QueueFull,
		SessionNotFound,
		SessionNotOpen,
		AgentNotReady,
		ProjectFolderMissing,
		HostStopping,
	}
}

/// `agent_tool/list`: the sessions that the caller started.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolList;

impl Method for AgentToolList {
	const NAME: &'static str = "agent_tool/list";
	const CHANGES_STATE: bool = false;

	type Parameters = AgentToolParameters;
	type Result = AgentToolListResult;
	type Error = AgentToolListError;
}

/// The result of `agent_tool/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolListResult {
	/// Those that the person has not settled, oldest first.
	pub sessions: Vec<StartedSession>,

	/// How many the person settled.
	pub settled: u64,
}

/// A started session, as its parent sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartedSession {
	pub session: SessionIdentifier,
	pub title: String,
	pub state: SessionState,

	/// When the turn that runs started, or the last one ended.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub since: Option<Timestamp>,

	/// The title of the permission request or the question that waits for the
	/// person.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub waits_for_person: Option<String>,

	/// How the last turn ended. Absent while one runs, and for one that failed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<StopReason>,

	/// What stopped the agent of the session.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,

	/// How many messages wait in its queue.
	pub queued: u64,

	/// How many sessions that it started it still waits for. With some, it has not
	/// finished, although no turn runs.
	#[serde(default)]
	pub waits_for_sessions: u64,

	/// Why its queue waits for the person.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub paused: Option<QueuePause>,

	/// What the session cost so far, when its agent says it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cost: Option<Cost>,
}

method_error! {
	/// The errors of `agent_tool/list`.
	pub enum AgentToolListError {
		CallerNotFound,
	}
}

/// `agent_tool/read`: the last messages of a session that the caller started,
/// without its tool calls and its thoughts.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolRead;

impl Method for AgentToolRead {
	const NAME: &'static str = "agent_tool/read";
	const CHANGES_STATE: bool = false;

	type Parameters = AgentToolReadParameters;
	type Result = AgentToolReadResult;
	type Error = AgentToolReadError;
}

/// The parameters of `agent_tool/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolReadParameters {
	pub secret: SessionSecret,
	pub session: SessionIdentifier,

	/// How many messages at most, the newest ones.
	pub messages: u32,
}

/// The result of `agent_tool/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolReadResult {
	/// Oldest first.
	pub messages: Vec<ReadMessage>,
}

/// A message of a session, as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadMessage {
	/// One of the role `user` is of the person, or starts with a line of the host
	/// that says which session wrote it.
	pub role: MessageRole,

	pub text: String,
}

method_error! {
	/// The errors of `agent_tool/read`.
	pub enum AgentToolReadError {
		CallerNotFound,
		SessionNotStartedByCaller,
	}
}

/// `agent_tool/stop`: stops a session that the caller started, and every one under
/// it.
///
/// It cancels their turns, and none of them wakes another one after that. A message
/// goes on with the session. No report of it follows, because the caller knows how
/// it ended, unless the report of an earlier turn still waits. Then both come.
#[derive(Debug, Clone, Copy)]
pub struct AgentToolStop;

impl Method for AgentToolStop {
	const NAME: &'static str = "agent_tool/stop";
	const CHANGES_STATE: bool = true;

	type Parameters = AgentToolStopParameters;
	type Result = AgentToolStopResult;
	type Error = AgentToolStopError;
}

/// The parameters of `agent_tool/stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolStopParameters {
	pub secret: SessionSecret,
	pub session: SessionIdentifier,
}

/// The result of `agent_tool/stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolStopResult {
	/// Whether something went on there: a turn of the session, or one that it waited
	/// for. Without it, a report that waits still comes.
	pub stopped: bool,
}

method_error! {
	/// The errors of `agent_tool/stop`.
	pub enum AgentToolStopError {
		CallerNotFound,
		SessionNotStartedByCaller,
	}
}
