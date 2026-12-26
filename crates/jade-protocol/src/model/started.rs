//! The topic `started/<identifier>`: what the sessions that a session started do
//! now (T-0200).

use crate::Cost;
use crate::PermissionRequest;
use crate::Question;
use crate::QueuePause;
use crate::SessionIdentifier;
use crate::StopReason;
use crate::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// How a turn of a started session ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndedTurn {
	pub started_at: Timestamp,

	/// When the turn ended. Absent when the host did not see it end, as after a
	/// crash.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended_at: Option<Timestamp>,

	/// Why the turn ended. Absent for one that failed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<StopReason>,

	/// What the session cost up to then, when its agent says it. Only with a report.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cost: Option<Cost>,
}

/// What a session does that another one started. Its title, its state and its error
/// are in the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartedEntry {
	pub session: SessionIdentifier,

	/// The title of the tool call that runs. Absent without one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub activity: Option<String>,

	/// When the turn that runs started, or the last one ended.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub since: Option<Timestamp>,

	/// How the last turn ended. Absent while one runs, and before the first one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_turn: Option<EndedTurn>,

	/// What the session cost so far, without those under it, when its agent says it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cost: Option<Cost>,

	/// The permission requests that wait for an answer, as in `SessionSnapshot`.
	pub permission_requests: Vec<PermissionRequest>,

	/// The questions that wait for an answer, as in `SessionSnapshot`.
	pub questions: Vec<Question>,

	/// How many sessions that it started it still waits for. With some, it has not
	/// finished, although it rests.
	#[serde(default)]
	pub waits_for_sessions: u64,

	/// Why its queue waits for the person, as in `PromptQueue`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub paused: Option<QueuePause>,

	/// The sessions under this one, at any level, that wait for the person: one with
	/// a permission request or a question, and one with the pause `wokenTooOften`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub waiting_below: Vec<SessionIdentifier>,
}

/// The update of kind `started/snapshot`: what the sessions do that a session
/// started, which replaces what the client had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartedSnapshot {
	/// Those that the session started itself and that are not settled, oldest first.
	pub sessions: Vec<StartedEntry>,

	/// What all sessions under this one cost so far, as in `StartedTotal`.
	pub total: Vec<Cost>,
}

/// The update of kind `started/total`: what all sessions under one cost so far, at
/// every level, also the settled ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartedTotal {
	/// One for each currency, in the order of their codes.
	pub total: Vec<Cost>,
}
