//! A write of the database that fails once, and a crash later. No report is lost
//! and none comes twice.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use rusqlite::Connection;
use serde_json::json;

/// Makes some writes fail until it drops.
struct FailingWrites {
	database: Connection,
}

impl FailingWrites {
	/// The writes of the work that a parent asks for.
	fn of_asked(host: &ToolHost) -> Self {
		return Self::before(host, "INSERT ON assignments WHEN NEW.stage = 'open'");
	}

	/// The writes of what a parent heard of it.
	fn of_told(host: &ToolHost) -> Self {
		return Self::before(host, "UPDATE OF stage ON assignments");
	}

	/// The writes of everything that happens in `session`, as when its rows are in a
	/// damaged place of the file.
	fn of_session(host: &ToolHost, session: &SessionIdentifier) -> Self {
		return Self::before(host, &format!("INSERT ON updates WHEN NEW.session = '{session}'"));
	}

	fn before(host: &ToolHost, write: &str) -> Self {
		let database = Connection::open(host.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
			.expect("the database opens");

		database
			.execute_batch(&format!("CREATE TRIGGER failing BEFORE {write} BEGIN SELECT RAISE(ABORT, 'a test'); END"))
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

	let failing = FailingWrites::of_asked(&host);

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
async fn a_report_whose_row_was_not_saved_does_not_come_again_after_a_crash() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;

	let failing = FailingWrites::of_told(&host);

	host.finish(&parent).await;
	host.until_reported(1).await;
	drop(failing);
	host.finish(&parent).await;

	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, []);
}

/// What a failed write kept of a report is older than the row of a turn that the parent
/// stopped after it.
#[tokio::test]
async fn a_row_that_was_not_saved_never_takes_back_a_newer_one() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;

	let failing = FailingWrites::of_told(&host);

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

/// Two turns of a started session that the parent heard about. The second one could not
/// be saved, and what the parent heard of it was not either (T-0227).
async fn told_without_its_turn() -> (ToolHost, SessionIdentifier, FailingWrites) {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;
	host.finish(&parent).await;
	host.until_reported(1).await;

	let failing = FailingWrites::of_session(&host, &started);

	host.message(&started, "More").await;
	host.finish(&started).await;
	host.finish(&parent).await;
	host.until_reported(2).await;

	return (host, started, failing);
}

#[tokio::test]
async fn a_session_whose_told_turn_was_not_saved_still_reports_what_it_does_after_a_crash() {
	let (mut host, started, failing) = told_without_its_turn().await;
	let parent = host.parent.clone();

	assert_eq!(host.crash().await, 1, "the parent heard of no turn that its session does not have");
	assert_eq!(letters(&host.snapshot(&started).await).len(), 1);
	drop(failing);
	assert_eq!(host.waiting().await.0, []);

	host.prompt(&parent, "Lead again").await;
	host.message(&started, "Again").await;

	host.finish_after_crash(&started).await;
	host.finish_after_crash(&parent).await;

	host.until_reported(3).await;
}

/// The session saves its turn after its parent saved the report of it.
#[tokio::test]
async fn a_turn_that_is_saved_after_its_report_is_not_reported_again() {
	let (mut host, started, failing) = told_without_its_turn().await;

	drop(failing);
	host.call("session/settle", &started).await;

	assert_eq!(host.crash().await, 2);
	assert_eq!(letters(&host.snapshot(&started).await).len(), 2, "both turns are saved");
	assert_eq!(host.waiting().await.0, []);
}

/// The database never had the session, so what the parent heard of it has no place there.
/// The conversation of the parent is saved all the same.
#[tokio::test]
async fn a_parent_is_saved_although_the_session_that_reports_to_it_never_was() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let failing = FailingWrites::before(&host, "INSERT ON sessions");
	let started = host.start("Task").await;

	drop(failing);
	host.finish(&started).await;
	host.until_reported(1).await;

	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, []);
	assert_eq!(host.details(&parent).error, None);
}

#[tokio::test]
async fn what_was_not_saved_goes_with_the_next_write_of_another_session_of_the_family() {
	let (mut host, started, failing) = told_without_its_turn().await;
	let parent = host.parent.clone();

	drop(failing);
	host.call("session/settle", &parent).await;

	assert_eq!(host.crash().await, 2);
	assert_eq!(letters(&host.snapshot(&started).await).len(), 2, "both turns are saved");
	assert_eq!(host.waiting().await.0, []);
}

#[tokio::test]
async fn what_was_not_saved_is_saved_when_nobody_writes() {
	let (mut host, started, failing) = told_without_its_turn().await;

	drop(failing);
	host.events_until("write-works").await;

	assert_eq!(host.crash().await, 2);
	assert_eq!(letters(&host.snapshot(&started).await).len(), 2, "both turns are saved");
	assert_eq!(host.waiting().await.0, []);
}

/// The person sees it on each session of the family that writes, also after an agent
/// started again, which takes the error of a session away.
#[tokio::test]
async fn a_family_that_is_not_saved_says_so_until_it_is() {
	let (mut host, started, failing) = told_without_its_turn().await;
	let parent = host.parent.clone();

	host.call("session/close", &started).await;
	host.prompt(&started, "Go on").await;
	host.wait_until("the agent", |host| return host.fixture.sessions.has_agent(&started))
		.await;

	for session in [&parent, &started] {
		let error = host.details(session).error.expect("it is not saved");

		assert!(error.message.contains("the host could not save the session"), "{error:?}");
	}

	let failures = host.events_until("write-failed").await;

	assert_eq!(failures.iter().filter(|line| return line.starts_with("write-failed")).count(), 1, "one for the family");
	drop(failing);
}
