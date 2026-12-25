use crate::MessageIdentifier;
use crate::SessionIdentifier;
use crate::Timestamp;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// Where the turn of a session is (D-0040).
	pub enum TurnState {
		/// The agent works on a prompt.
		Running = "running",

		/// No turn runs.
		Idle = "idle",

		/// The turn waits for the person to answer a permission request or a
		/// question.
		WaitingForAnswer = "waitingForAnswer",
	}
}

open_enum! {
	/// Why a turn ended.
	pub enum StopReason {
		/// The agent finished the turn.
		TurnEnded = "turnEnded",

		/// The turn reached a limit of the agent, such as its maximum of tokens
		/// or of requests in a turn.
		LimitReached = "limitReached",

		/// The agent refused to go on.
		Refused = "refused",

		/// The person cancelled the turn.
		Cancelled = "cancelled",

		/// The host set it: the agent's process ended during the turn (T-0010).
		AgentExited = "agentExited",

		/// The host set it: the host stopped during the turn, and the session
		/// was interrupted (D-0042).
		HostStopped = "hostStopped",
	}
}

/// The state of a session's turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
	pub state: TurnState,

	/// Why the last turn ended. Only an idle turn has one, and an agent can end
	/// a turn without saying why, as when the turn failed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<StopReason>,
}

impl Default for Turn {
	fn default() -> Self {
		return Self { state: TurnState::Idle, stop_reason: None };
	}
}

/// The update of kind `session/turn`: the turn of the session changed state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TurnUpdate {
	pub session: SessionIdentifier,
	pub state: TurnState,

	/// Why the turn ended, when the state is idle.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<StopReason>,

	/// When the newest turn started and ended. A client keeps them with the
	/// times of the earlier turns, under the turn's prompt.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub times: Option<TurnTimes>,
}

/// When one turn ran. The person's message that started the turn identifies
/// it, so a client finds the times of a turn of the transcript from the
/// turn's first message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TurnTimes {
	/// The person's message that started the turn.
	pub prompt: MessageIdentifier,

	pub started_at: Timestamp,

	/// When the turn ended. A turn that runs has no end, and neither has a
	/// turn that the host did not see end, as when it crashed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended_at: Option<Timestamp>,

	/// Why the turn ended, as in `Turn`. The state of the session says it only of
	/// the last turn (T-0200). A turn of a host from before has none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<StopReason>,
}
