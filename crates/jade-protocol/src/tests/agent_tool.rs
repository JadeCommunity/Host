//! What the agent of a session asks of the host (T-0200).

use super::TestResult;
use super::assert_round_trip;
use super::method_error::assert_errors_round_trip;
use super::samples;
use crate::AgentIdentifier;
use crate::AgentState;
use crate::AgentToolIntroduceError;
use crate::AgentToolIntroduceResult;
use crate::AgentToolListError;
use crate::AgentToolListResult;
use crate::AgentToolMessageError;
use crate::AgentToolMessageParameters;
use crate::AgentToolMessageResult;
use crate::AgentToolParameters;
use crate::AgentToolReadError;
use crate::AgentToolReadParameters;
use crate::AgentToolReadResult;
use crate::AgentToolStartError;
use crate::AgentToolStartParameters;
use crate::AgentToolStartResult;
use crate::AgentToolStopError;
use crate::AgentToolStopParameters;
use crate::AgentToolStopResult;
use crate::Cost;
use crate::MessageRole;
use crate::ProjectIdentifier;
use crate::QueuePause;
use crate::ReadMessage;
use crate::SessionSecret;
use crate::SessionState;
use crate::StartedSession;
use crate::StopReason;
use crate::Timestamp;
use crate::error_code;
use crate::method::reason;
use serde_json::json;

fn secret() -> SessionSecret {
	return SessionSecret::new("0123456789abcdef");
}

#[test]
fn the_requests_and_the_results_come_back_the_same() -> TestResult {
	let session = samples::session_identifier;

	assert_round_trip(&AgentToolParameters { secret: secret() })?;

	for parent in [None, Some(session())] {
		assert_round_trip(&AgentToolIntroduceResult { session: session(), parent })?;
	}

	for (model, effort) in [(None, None), (Some("example/large".to_owned()), Some("low".to_owned()))] {
		assert_round_trip(&AgentToolStartParameters {
			secret: secret(),
			title: "Whole command".to_owned(),
			brief: "Read the brief".to_owned(),
			model,
			effort,
		})?;
	}

	assert_round_trip(&AgentToolStartResult { session: session() })?;

	for session in [None, Some(session())] {
		let text = "Go on".to_owned();

		assert_round_trip(&AgentToolMessageParameters { secret: secret(), session, text })?;
	}

	assert_round_trip(&AgentToolMessageResult { queued: true })?;
	assert_round_trip(&AgentToolReadParameters { secret: secret(), session: session(), messages: 3 })?;
	assert_round_trip(&AgentToolReadResult {
		messages: vec![ReadMessage { role: MessageRole::Assistant, text: "Done".to_owned() }],
	})?;

	assert_round_trip(&AgentToolStopParameters { secret: secret(), session: session() })?;
	assert_round_trip(&AgentToolStopResult { stopped: true })?;

	let started = StartedSession {
		session: session(),
		title: "Whole command".to_owned(),
		state: SessionState::Active,
		since: Some(Timestamp(1_797_552_072_000)),
		waits_for_person: None,
		stop_reason: Some(StopReason::TurnEnded),
		error: None,
		queued: 0,
		cost: Some(Cost { amount: 4.1, currency: "USD".to_owned() }),
		waits_for_sessions: 2,
		paused: Some(QueuePause::HostStopped),
	};

	let waiting = StartedSession {
		state: SessionState::Working,
		waits_for_person: Some("Run a command".to_owned()),
		stop_reason: None,
		error: Some("the model is gone".to_owned()),
		..started.clone()
	};

	assert_round_trip(&AgentToolListResult { sessions: vec![started, waiting], settled: 2 })?;

	return Ok(());
}

#[test]
fn a_secret_travels_as_it_is_and_no_debug_text_has_it() -> TestResult {
	let parameters = AgentToolParameters { secret: secret() };

	assert_eq!(serde_json::to_value(&parameters)?, json!({ "secret": "0123456789abcdef" }));
	assert!(!format!("{parameters:?}").contains("0123456789abcdef"));

	return Ok(());
}

#[test]
fn every_error_of_the_tools_comes_back_the_same() -> TestResult {
	let session = samples::session_identifier;
	let caller = || return reason::CallerNotFound {};
	let not_started = || return reason::SessionNotStartedByCaller { session: session() };
	let limit = || return reason::StartedLimitReached { maximum: 8 };
	let too_large = || return reason::PromptTooLarge { length: 30, maximum: 20 };

	let not_ready = || {
		return reason::AgentNotReady { agent: AgentIdentifier::new("pi"), state: AgentState::Missing, hint: None };
	};

	let folder_missing = || {
		return reason::ProjectFolderMissing { project: ProjectIdentifier::new("p1"), folder: "/gone".to_owned() };
	};

	let model_not_offered =
		reason::ModelNotOffered { agent: AgentIdentifier::new("pi"), model: "small".to_owned(), effort: None };

	let start_failed = reason::SessionStartFailed { session: session(), problem: "the model is gone".to_owned() };

	assert_errors_round_trip(vec![(
		AgentToolIntroduceError::from(caller()),
		error_code::CALLER_NOT_FOUND,
		"callerNotFound",
	)])?;

	assert_errors_round_trip(vec![
		(AgentToolStartError::from(caller()), error_code::CALLER_NOT_FOUND, "callerNotFound"),
		(
			AgentToolStartError::from(reason::UnfinishedLimitReached { maximum: 100 }),
			error_code::UNFINISHED_LIMIT_REACHED,
			"unfinishedLimitReached",
		),
		(AgentToolStartError::from(limit()), error_code::STARTED_LIMIT_REACHED, "startedLimitReached"),
		(AgentToolStartError::from(reason::NameEmpty {}), error_code::NAME_EMPTY, "nameEmpty"),
		(AgentToolStartError::from(too_large()), error_code::PROMPT_TOO_LARGE, "promptTooLarge"),
		(AgentToolStartError::from(model_not_offered), error_code::MODEL_NOT_OFFERED, "modelNotOffered"),
		(AgentToolStartError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(AgentToolStartError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(AgentToolStartError::from(start_failed), error_code::SESSION_START_FAILED, "sessionStartFailed"),
		(AgentToolStartError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
	])?;

	assert_errors_round_trip(vec![
		(AgentToolMessageError::from(caller()), error_code::CALLER_NOT_FOUND, "callerNotFound"),
		(
			AgentToolMessageError::from(not_started()),
			error_code::SESSION_NOT_STARTED_BY_CALLER,
			"sessionNotStartedByCaller",
		),
		(AgentToolMessageError::from(reason::TurnStopped {}), error_code::TURN_STOPPED, "turnStopped"),
		(
			AgentToolMessageError::from(reason::ParentUnavailable {}),
			error_code::PARENT_UNAVAILABLE,
			"parentUnavailable",
		),
		(AgentToolMessageError::from(limit()), error_code::STARTED_LIMIT_REACHED, "startedLimitReached"),
		(AgentToolMessageError::from(too_large()), error_code::PROMPT_TOO_LARGE, "promptTooLarge"),
		(
			AgentToolMessageError::from(reason::QueueFull { session: session(), maximum: 20 }),
			error_code::QUEUE_FULL,
			"queueFull",
		),
		(
			AgentToolMessageError::from(reason::SessionNotFound { session: session() }),
			error_code::SESSION_NOT_FOUND,
			"sessionNotFound",
		),
		(
			AgentToolMessageError::from(reason::SessionNotOpen { session: session() }),
			error_code::SESSION_NOT_OPEN,
			"sessionNotOpen",
		),
		(AgentToolMessageError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(AgentToolMessageError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(AgentToolMessageError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
	])?;

	assert_errors_round_trip(vec![(
		AgentToolListError::from(caller()),
		error_code::CALLER_NOT_FOUND,
		"callerNotFound",
	)])?;

	assert_errors_round_trip(vec![
		(AgentToolReadError::from(caller()), error_code::CALLER_NOT_FOUND, "callerNotFound"),
		(
			AgentToolReadError::from(not_started()),
			error_code::SESSION_NOT_STARTED_BY_CALLER,
			"sessionNotStartedByCaller",
		),
	])?;

	assert_errors_round_trip(vec![
		(AgentToolStopError::from(caller()), error_code::CALLER_NOT_FOUND, "callerNotFound"),
		(
			AgentToolStopError::from(not_started()),
			error_code::SESSION_NOT_STARTED_BY_CALLER,
			"sessionNotStartedByCaller",
		),
	])?;

	return Ok(());
}

#[test]
fn a_cost_reads_as_money_and_a_tiny_one_is_not_nothing() {
	let cases =
		[(4.1, "USD", "$4.10"), (0.0013, "USD", "less than $0.01"), (0.0, "USD", "$0.00"), (12.0, "EUR", "12.00 EUR")];

	for (amount, currency, text) in cases {
		assert_eq!(Cost { amount, currency: currency.to_owned() }.to_string(), text);
	}
}
