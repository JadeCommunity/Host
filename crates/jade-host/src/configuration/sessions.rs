use super::ConfigurationError;
use serde::Deserialize;
use std::time::Duration;

/// How long an agent has to start when the configuration file says nothing
/// (D-0080).
pub const DEFAULT_START_LIMIT: Duration = Duration::from_secs(120);

/// How many sessions that agents started have a turn at the same time, when
/// nobody says it (D-0160).
pub const DEFAULT_STARTED_AT_ONCE: u64 = 8;

/// The most of them that a person can set. Each one is a process that takes 115
/// to 245 MB, so more would not fit in the memory of any host today.
pub const MAXIMUM_STARTED_AT_ONCE: u64 = 64;

/// How many times in a row other sessions wake an agent without a word of the
/// person, when nobody says it (T-0200).
pub const DEFAULT_WAKES_IN_A_ROW: u64 = 50;

/// The most of them that a person can set.
pub const MAXIMUM_WAKES_IN_A_ROW: u64 = 1000;

/// What the configuration file says about sessions, under `[sessions]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionsConfiguration {
	/// How many seconds the agent of a session has, once its process runs, to
	/// write its first line.
	pub start_limit_seconds: Option<u64>,

	/// How many sessions that agents started have a turn at the same time. It wins
	/// over what a client set.
	pub started_at_once: Option<u64>,

	/// How many times in a row other sessions wake an agent without a word of the
	/// person, before it pauses. It wins over what a client set.
	pub wakes_in_a_row: Option<u64>,
}

impl SessionsConfiguration {
	/// The time limit for the start of a session: the one of the file, or
	/// [`DEFAULT_START_LIMIT`].
	#[must_use]
	pub fn start_limit(&self) -> Duration {
		return self.start_limit_seconds.map_or(DEFAULT_START_LIMIT, Duration::from_secs);
	}

	pub(super) fn validate(&self) -> Result<(), ConfigurationError> {
		if self.start_limit_seconds == Some(0) {
			return Err(ConfigurationError::invalid("sessions.start_limit_seconds", "the limit must be at least 1"));
		}

		if self
			.started_at_once
			.is_some_and(|sessions| return sessions > MAXIMUM_STARTED_AT_ONCE)
		{
			return Err(ConfigurationError::invalid(
				"sessions.started_at_once",
				format!("the limit must be at most {MAXIMUM_STARTED_AT_ONCE}"),
			));
		}

		if self
			.wakes_in_a_row
			.is_some_and(|wakes| return !(1..=MAXIMUM_WAKES_IN_A_ROW).contains(&wakes))
		{
			return Err(ConfigurationError::invalid(
				"sessions.wakes_in_a_row",
				format!("the limit must be from 1 to {MAXIMUM_WAKES_IN_A_ROW}"),
			));
		}

		return Ok(());
	}
}
