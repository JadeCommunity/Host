//! A host that crashes. No report is lost, and none comes twice.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::agent::tests::write_ahead_log::after_each_write;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use jade_protocol::QueuePause;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::TranscriptEntry;
use rusqlite::Connection;

impl ToolHost {
	/// Another host takes the place of this one, which ended without a word. Returns
	/// how many reports the transcript of the parent has.
	pub(super) async fn crash(&mut self) -> usize {
		let crashed = self.fixture.crash_and_restart().await;

		self.client = self.fixture.client().await;
		self.crashed.push(crashed);

		return letters(&self.snapshot(&self.parent.clone()).await).len();
	}

	/// The sessions whose reports wait, and why.
	pub(super) async fn waiting(&self) -> (Vec<SessionIdentifier>, Option<QueuePause>) {
		let queue = self.snapshot(&self.parent).await.queue;

		return (queue.reports, queue.paused);
	}
}

#[tokio::test]
async fn a_report_that_waits_when_the_host_crashes_comes_once_after_it() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;
	host.finish(&started).await;

	assert_eq!(host.crash().await, 0);
	assert!(host.details(&parent).queue_paused, "the index says it before anything reads the queue");
	assert_eq!(host.waiting().await, (vec![started.clone()], Some(QueuePause::HostStopped)));

	host.call("queue/continue", &parent).await;

	let [report] = host.until_reported(1).await.try_into().expect("one report");

	assert!(report.contains(". It finished after ") && report.ends_with("\n\n> the answer"), "{report}");

	// The parent got it, and the host crashes in the turn that it started.
	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await, (Vec::new(), None));
	assert_eq!(host.reports().len(), 1);
}

#[tokio::test]
async fn a_session_that_a_crash_cuts_short_is_reported_as_interrupted() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let first = host.start("First").await;
	let second = host.start("Second").await;

	assert_eq!(host.crash().await, 0);
	assert_eq!(host.waiting().await.0, [first.clone(), second]);

	host.call("queue/continue", &parent).await;
	host.until_reported(1).await;

	let snapshot = host.snapshot(&parent).await;
	let (_, texts) = letters(&snapshot).remove(0);

	assert_eq!(texts.len(), 2);
	assert!(
		texts
			.iter()
			.all(|text| return text.contains(". It was interrupted, because the host stopped. It wrote nothing."))
	);

	// The session goes on with the next message, and reports again.
	assert!(!host.message(&first, "Try again").await);
	host.client.subscribe(&first).await;
	host.finish(&first).await;
	host.client.subscribe(&parent).await;
	host.finish(&parent).await;

	let reports = host.until_reported(2).await;

	assert!(reports[1].contains("\"First\"") && reports[1].contains(". It finished after "), "{reports:?}");
}

/// The parent heard that the person stopped a session, the host ends, and the person
/// corrects the session on the next one (T-0224).
#[tokio::test]
async fn a_correction_after_a_crash_is_reported_too() {
	let mut host = ToolHost::new(&working_script()).await;
	let started = host.start("Task").await;

	host.until_ready(&started).await;
	host.call("session/cancel", &started).await;
	host.until_reported(1).await;

	assert_eq!(host.crash().await, 1);

	host.prompt(&started, "Do it in another way").await;
	host.finish_after_crash(&started).await;

	let result = host.until_reported(2).await.remove(1);

	assert!(result.contains(" and the person went on with it after that. It finished"), "{result}");

	assert_eq!(host.crash().await, 2);
	assert_eq!(host.waiting().await.0, []);
}

/// The person settled the parent while a session under it worked, and the host ends
/// before both are done. Nothing goes on there any more, so both settle.
#[tokio::test]
async fn a_session_that_was_to_settle_does_so_on_the_next_host() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	host.call("session/settle", &parent).await;

	assert!(host.details(&parent).settles_after_turn);

	host.crash().await;

	for session in [&parent, &started] {
		assert_eq!(host.state(session), (SessionState::Settled, false));
	}

	host.call("session/bring_back", &parent).await;

	assert_eq!(host.waiting().await.0, [started], "its report still waits");
}

/// A host that ends in order writes how each turn ended, and its reports wait as
/// after a crash.
#[tokio::test]
async fn a_host_that_stops_wakes_nobody_and_the_next_one_has_the_reports() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	host.fixture.restart().await;
	host.client = host.fixture.client().await;

	assert_eq!(host.waiting().await, (vec![started.clone()], Some(QueuePause::HostStopped)));
	assert_eq!(host.details(&started).state, SessionState::Active);
	assert!(!host.fixture.sessions.has_agent(&parent));

	host.call("queue/continue", &parent).await;

	let reports = host.until_reported(1).await;

	assert!(reports[0].contains(". It was interrupted, because the host stopped after "), "{reports:?}");
}

/// Looks at the database after each of its writes, as a crash would leave it. A
/// turn that ended is a report still to come, or in the transcript of the parent.
#[tokio::test]
async fn a_crash_after_any_write_leaves_each_report_to_come_or_told() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.message(&first, "And this").await;
	host.finish(&first).await;
	host.wait_until("the second turn", |host| return host.read_by_agents().len() == 4)
		.await;
	host.finish(&second).await;
	host.finish(&parent).await;
	host.until_reported(1).await;
	host.finish(&first).await;
	host.finish(&parent).await;
	host.until_reported(2).await;

	let database = host.fixture.session_folders().with_file_name(DATABASE_FILE_NAME);
	let mut states = Vec::new();

	after_each_write(&database, |folder| {
		let store = SessionStore::open(&folder.join(DATABASE_FILE_NAME)).expect("the store opens");
		let sessions = store.sessions().expect("the sessions read");

		if !sessions.iter().any(|session| return session.details.identifier == parent) {
			return;
		}

		let cache = store.cache(&parent).expect("the cache reads");

		// The turns that the transcript of the parent tells about.
		let told = cache
			.transcript
			.iter()
			.filter_map(|entry| {
				return match entry {
					TranscriptEntry::Message(message) => Some(message.senders.len()),
					_ => None,
				};
			})
			.sum::<usize>();

		// Every turn has ended when a host finds it, so what is open is a report to come.
		let (asked, open): (usize, usize) = Connection::open(folder.join(DATABASE_FILE_NAME))
			.and_then(|database| {
				return database.query_row(
					"SELECT count(*), count(*) FILTER (WHERE stage = 'open') FROM assignments",
					[],
					|row| return Ok((row.get(0)?, row.get(1)?)),
				);
			})
			.expect("the rows read");

		assert_eq!(asked, open + told, "each turn is to come or told, and never both");
		assert_eq!(open == 0, cache.reports.is_empty());
		states.push((asked, open, told));
	});

	states.dedup();

	// Both start, and one goes on with the message. The reports of the first turn of one and that of the other go
	// together, and then that of the last turn.
	assert_eq!(states, [(0, 0, 0), (1, 1, 0), (2, 2, 0), (3, 3, 0), (3, 1, 2), (3, 0, 3)]);
}
