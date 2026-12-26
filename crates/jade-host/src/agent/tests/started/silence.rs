//! A parent that waits for work which nobody goes on with.

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::SessionOptions;
use crate::agent::tests::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::QueuePause;
use rusqlite::Connection;
use std::time::Duration;
use tokio::time::sleep;

const LOOK: Duration = Duration::from_millis(50);

async fn host() -> ToolHost {
	let options = SessionOptions { silence_look: LOOK, ..SessionOptions::default() };

	return ToolHost::of(Fixture::with_options(&working_script(), options)).await;
}

/// The database has work of a turn that is nowhere, so no report of it can ever come.
#[tokio::test]
async fn a_parent_that_nobody_wakes_pauses_and_says_whom_it_waits_for() {
	let mut host = host().await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	host.finish(&started).await;
	host.until_reported(1).await;

	Connection::open(host.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
		.expect("the database opens")
		.execute(
			"INSERT INTO assignments (session, first_turn, last_turn, resumed, stage)
			VALUES (?1, 'gone', 'gone', FALSE, 'open')",
			[started.as_str()],
		)
		.expect("the row is written");

	host.crash().await;
	host.prompt(&parent, "Go on").await;
	host.finish_after_crash(&parent).await;
	host.wait_until("the pause", |host| return host.details(&parent).queue_paused)
		.await;

	let error = host.details(&parent).error.expect("it says why");

	assert!(
		error
			.message
			.contains("waits for the result of \"Task\", and nothing brings it."),
		"{error:?}"
	);
	assert_eq!(host.waiting().await.1, Some(QueuePause::TurnNotFinished));

	host.events_until("nobody-goes-on").await;
	host.prompt(&parent, "Then without it").await;

	let details = host.details(&parent);

	assert_eq!((details.error, details.queue_paused), (None, false), "the person goes on");
}

#[tokio::test]
async fn a_parent_whose_sessions_work_for_long_is_left_alone() {
	let mut host = host().await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	sleep(LOOK * 8).await;

	assert_eq!((host.details(&parent).queue_paused, host.details(&parent).error), (false, None));

	host.finish(&started).await;
	host.until_reported(1).await;
}
