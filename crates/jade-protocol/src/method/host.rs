use super::Empty;
use super::Method;
use super::NoError;
use super::error::method_error;
use crate::PluginIdentifier;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::fmt;

/// `host/status`: what the host is doing (T-0045).
#[derive(Debug, Clone, Copy)]
pub struct HostStatus;

impl Method for HostStatus {
	const NAME: &'static str = "host/status";
	const CHANGES_STATE: bool = false;

	type Parameters = Empty;
	type Result = HostStatusResult;
	type Error = NoError;
}

/// `host/stop`: ends the host, unless that ends work of a session (T-0158).
///
/// The host decides and closes itself to new work in one step, so no turn
/// starts between the two. When sessions work, it goes on and answers with the
/// error `sessionsWorking`. Otherwise it refuses what would start a turn or an
/// agent from then on, with the error `hostStopping`, answers, and stops as a
/// signal stops it (D-0042).
///
/// The connection can close before the answer arrives, because the host ends.
/// The host answers whenever it goes on, so that means that it stops.
#[derive(Debug, Clone, Copy)]
pub struct HostStop;

impl Method for HostStop {
	const NAME: &'static str = "host/stop";
	const CHANGES_STATE: bool = true;

	type Parameters = Empty;
	type Result = ();
	type Error = HostStopError;
}

method_error! {
	/// Why the host goes on after `host/stop`.
	pub enum HostStopError {
		SessionsWorking,
	}
}

/// How many sessions have work that ends with the host. A session that waits
/// for the person does not count as working.
///
/// A prompt in a queue is no work. A queue that goes on has a turn before it,
/// which counts, and a paused one is the same for the next host (T-0021).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSessions {
	/// The sessions whose agent works in a turn.
	pub working: u64,

	/// The sessions that wait for an answer of the person, in a turn or after
	/// one.
	pub waiting_for_person: u64,

	/// The requests that the host took and that have not started their turn or
	/// their agent yet. They run for a moment, and the turn counts above then.
	pub starting: u64,
}

impl HostSessions {
	/// Whether the host can stop without ending work.
	#[must_use]
	pub const fn is_idle(&self) -> bool {
		return self.working == 0 && self.waiting_for_person == 0 && self.starting == 0;
	}
}

/// Such as `2 sessions work, 1 session waits for the person`.
impl fmt::Display for HostSessions {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.is_idle() {
			return formatter.write_str("no session works");
		}

		let counts = [
			(self.working, "works", "work"),
			(self.waiting_for_person, "waits for the person", "wait for the person"),
			(self.starting, "starts", "start"),
		];

		let mut separator = "";

		for (count, one, many) in counts {
			match count {
				0 => continue,
				1 => write!(formatter, "{separator}1 session {one}")?,
				_ => write!(formatter, "{separator}{count} sessions {many}")?,
			}

			separator = ", ";
		}

		return Ok(());
	}
}

/// A plugin that the host loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoadedPlugin {
	pub identifier: PluginIdentifier,
	pub version: String,

	/// Whether the person or the configuration file turned the plugin off, at the time
	/// of the answer (T-0246).
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub off: bool,
}

/// A plugin that the host did not load (T-0008).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailedPlugin {
	/// The plugin's identifier, or the path of its folder when the manifest
	/// could not be read.
	pub plugin: String,

	/// Why the plugin did not load.
	pub reason: String,
}

/// The result of `host/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResult {
	/// The version of the host.
	pub version: String,

	/// The path of the state directory.
	pub state_directory: String,

	/// The path of the socket the host listens on.
	pub socket: String,

	pub loaded_plugins: Vec<LoadedPlugin>,
	pub failed_plugins: Vec<FailedPlugin>,

	/// The problems the host found in its configuration, for the person.
	pub configuration_problems: Vec<String>,

	/// Whether the host captured the environment of the login shell (D-0043).
	pub environment_captured: bool,

	/// Why the capture failed, when it did.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub environment_problem: Option<String>,

	/// What the sessions do at the time of the answer. Absent from a host that
	/// is older than the field (T-0158).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sessions: Option<HostSessions>,
}
