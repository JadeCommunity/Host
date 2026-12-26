//! What the sessions that a session started do (T-0200).

use crate::Cost;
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
