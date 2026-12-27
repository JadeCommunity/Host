//! A parent that waits for work which nobody goes on with.

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::SessionOptions;
use crate::agent::tests::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::QueuePause;
use jade_protocol::SessionIdentifier;
use rusqlite::Connection;
use std::time::Duration;
use tokio::time::sleep;

const LOOK: Duration = Duration::from_millis(50);

/// What the person reads about the session "Task".
const NOTICE: &str = "waits for a result of \"Task\", and nothing brings it.";

impl ToolHost {
	pub(super) fn database(&self) -> Connection {
		return Connection::open(self.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
			.expect("the database opens");
	}

	/// Gives `session` work of a turn that is nowhere, so no report of it can come. The
	/// next host finds it.
	fn write_gone_work(&self, session: &SessionIdentifier) {
		self.database()
			.execute(
				"INSERT INTO assignments (session, first_turn, last_turn, resumed, stage)
				VALUES (?1, 'gone', 'gone', FALSE, 'open')",
				[session.as_str()],
			)
			.expect("the row is written");
	}

	/// Finishes the turn of `session`, which then rests for many looks.
	async fn rests_in_peace(&mut self, session: &SessionIdentifier) {
		self.finish_after_crash(session).await;
		sleep(LOOK * 8).await;

		let details = self.details(session);

		assert_eq!((details.error, details.queue_paused), (None, false), "the person heard of it once");
	}
}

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

	host.write_gone_work(&started);
	host.crash().await;
	host.prompt(&parent, "Go on").await;
	host.finish_after_crash(&parent).await;
	host.wait_until("the pause", |host| return host.details(&parent).queue_paused)
		.await;

	let error = host.details(&parent).error.expect("it says why");

	assert!(error.message.contains(NOTICE), "{error:?}");
	assert_eq!(host.waiting().await.1, Some(QueuePause::TurnNotFinished));

	host.events_until("nobody-goes-on").await;
	host.prompt(&parent, "Then without it").await;
	host.rests_in_peace(&parent).await;
	assert_eq!(
		host.events_until("nobody-goes-on")
			.await
			.iter()
			.filter(|line| return line.starts_with("still-nobody"))
			.count(),
		1
	);

	// The next host does not say it again either.
	host.crash().await;
	assert!(!host.details(&parent).queue_paused);
	host.prompt(&parent, "And now?").await;
	host.rests_in_peace(&parent).await;

	// The work ended after all, and its report still comes.
	host.database()
		.execute(
			"UPDATE assignments SET last_turn = (SELECT min(first_turn) FROM assignments WHERE stage = 'told')
			WHERE first_turn = 'gone'",
			[],
		)
		.expect("the row is written");

	host.crash().await;
	host.prompt(&parent, "Any news?").await;
	host.finish_after_crash(&parent).await;
	host.until_reported(2).await;
}

/// A session in the middle waits for nobody, so the one above it hears of what it did.
#[tokio::test]
async fn a_session_that_waits_for_nobody_still_reports_to_its_own_parent() {
	let mut host = host().await;
	let top = host.parent.clone();

	host.prompt(&top, "Lead").await;

	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;

	let bottom = host.start_under(&middle, "Bottom").await;

	host.finish(&bottom).await;
	host.finish(&middle).await;
	host.until_report_of("Bottom").await;
	host.finish(&middle).await;
	host.finish(&top).await;
	host.until_report_of("Middle").await;
	host.write_gone_work(&bottom);
	host.crash().await;

	host.prompt(&top, "Lead").await;
	assert!(!host.message(&middle, "Go on").await);
	host.finish_after_crash(&middle).await;
	host.finish_after_crash(&top).await;
	host.until_reports_of("Middle", 2).await;

	assert!(
		host.details(&middle)
			.error
			.is_some_and(|error| return error.message.contains("\"Bottom\""))
	);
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
