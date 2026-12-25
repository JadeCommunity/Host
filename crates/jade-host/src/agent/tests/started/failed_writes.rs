//! A write of the database that fails once, and a crash later. No report is lost
//! and none comes twice.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::SessionState;
use rusqlite::Connection;
use serde_json::json;

/// Makes the writes of a column of the sessions fail until it drops.
struct FailingWrites {
	database: Connection,
}

impl FailingWrites {
	fn of(host: &ToolHost, column: &str) -> Self {
		let database = Connection::open(host.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
			.expect("the database opens");

		database
			.execute_batch(&format!(
				"CREATE TRIGGER failing BEFORE UPDATE OF {column} ON sessions BEGIN SELECT RAISE(ABORT, 'a test'); END"
			))
			.expect("the trigger is made");

		return Self { database };
	}
}

impl Drop for FailingWrites {
	fn drop(&mut self) {
		self.database.execute_batch("DROP TRIGGER failing").expect("the trigger goes");
	}
}

#[tokio::test]
async fn a_turn_whose_start_was_not_saved_is_still_reported_after_a_crash() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;
	host.finish(&parent).await;
	host.until_reported(1).await;

	let failing = FailingWrites::of(&host, "asked_turn");

	assert!(!host.message(&started, "More").await);
	drop(failing);

	host.finish(&started).await;
	host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
		.await;

	assert_eq!(host.snapshot(&parent).await.queue.reports, std::slice::from_ref(&started));
	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, [started]);
}

#[tokio::test]
async fn a_report_whose_mark_was_not_saved_does_not_come_again_after_a_crash() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;

	let failing = FailingWrites::of(&host, "reported_turn");

	host.finish(&parent).await;
	host.until_reported(1).await;
	drop(failing);
	host.finish(&parent).await;

	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, []);
}

/// The mark of a report that a failed write kept is older than the one of a turn
/// that the parent stopped after it.
#[tokio::test]
async fn a_mark_that_was_not_saved_never_takes_the_place_of_a_newer_one() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;

	let failing = FailingWrites::of(&host, "reported_turn");

	host.finish(&parent).await;
	host.until_reported(1).await;
	host.message(&started, "More").await;

	host.tool(&parent, "stop", json!({ "session": started }))
		.await
		.expect("it stops");

	drop(failing);

	host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
		.await;

	host.finish(&parent).await;

	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, [], "neither the report that came nor the turn that the parent stopped");
	assert_eq!(letters(&host.snapshot(&started).await).len(), 2);
}
