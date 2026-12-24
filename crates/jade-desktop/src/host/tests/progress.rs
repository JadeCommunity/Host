use std::time::Duration;

use jade_client::ConnectionState as ClientState;
use jade_protocol::NoCommonVersion;
use jade_protocol::ProtocolVersion;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::VersionRange;

use crate::host::HostFailure;
use crate::host::progress::Progress;
use crate::shell::ConnectionState;

fn reconnecting(failed_attempts: u32) -> ClientState {
	return ClientState::Reconnecting { failed_attempts, delay: Duration::from_millis(100) };
}

fn failure() -> HostFailure {
	return HostFailure { reason: "boom".to_owned(), log_file: None };
}

#[test]
fn progress_starts_a_host_once_when_the_first_attempt_fails() {
	let mut progress = Progress::default();

	assert!(!progress.observe(&ClientState::Connecting));
	assert!(progress.observe(&reconnecting(1)));
	assert!(!progress.observe(&reconnecting(2)));
	assert!(!progress.observe(&reconnecting(1)));
}

#[test]
fn progress_starts_no_host_for_a_connection_that_was_just_lost() {
	let mut progress = Progress::default();

	assert!(!progress.observe(&reconnecting(0)));
}

#[test]
fn progress_starts_no_host_after_the_client_connected() {
	let mut progress = Progress::default();

	assert!(!progress.observe(&ClientState::Connected));
	assert!(!progress.observe(&reconnecting(1)));
}

#[test]
fn progress_starts_no_host_when_the_version_is_not_supported() {
	let mut progress = Progress::default();
	let error = NoCommonVersion {
		client: SUPPORTED_VERSIONS,
		host: VersionRange { minimum: ProtocolVersion(3), maximum: ProtocolVersion(3) },
	};

	assert!(!progress.observe(&ClientState::VersionNotSupported(error)));
	assert_eq!(
		progress.display(&ClientState::VersionNotSupported(error)),
		ConnectionState::VersionNotSupported { application: error.client, host: error.host }
	);
}

#[test]
fn progress_shows_connecting_until_a_host_answered_once_and_reconnecting_after() {
	let mut progress = Progress::default();

	assert_eq!(progress.display(&ClientState::Connecting), ConnectionState::Connecting);
	assert_eq!(progress.display(&reconnecting(3)), ConnectionState::Connecting);

	progress.observe(&ClientState::Connected);

	assert_eq!(progress.display(&ClientState::Connected), ConnectionState::Connected);
	assert_eq!(progress.display(&reconnecting(0)), ConnectionState::Reconnecting);
}

#[test]
fn progress_shows_the_failure_of_a_host_that_ended_before_any_connection() {
	let mut progress = Progress::default();

	progress.observe(&reconnecting(1));
	progress.record(failure());

	assert_eq!(
		progress.display(&reconnecting(2)),
		ConnectionState::HostDidNotStart { reason: "boom".to_owned(), log_file: None }
	);

	progress.observe(&ClientState::Connected);

	assert_eq!(progress.display(&ClientState::Connected), ConnectionState::Connected);
	assert_eq!(progress.display(&reconnecting(0)), ConnectionState::Reconnecting);
}

#[test]
fn progress_ignores_the_end_of_a_host_after_the_client_connected() {
	let mut progress = Progress::default();

	progress.observe(&ClientState::Connected);
	progress.record(failure());

	assert_eq!(progress.display(&reconnecting(0)), ConnectionState::Reconnecting);
}
