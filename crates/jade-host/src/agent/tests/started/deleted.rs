//! A session that the person deletes, with every one under it (T-0163).

use super::super::unreadable::Unreadable;
use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::QueuePause;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionDeleteError;
use jade_protocol::SessionDeletion;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::Update;
use jade_protocol::error_code;
use jade_protocol::method::MethodError;
use rusqlite::Connection;
use serde_json::json;
use std::collections::BTreeSet;

/// The line that the parent of a deleted session reads.
const NEWS: &str = " The person deleted it, with every session under it, so nothing more comes from it.";

/// The person's session, one that it started, and one that this started. All of them have
/// a turn.
struct Levels {
	host: ToolHost,
	top: SessionIdentifier,
	middle: SessionIdentifier,
	bottom: SessionIdentifier,
}

impl Levels {
	async fn new() -> Self {
		let mut host = ToolHost::new(&working_script()).await;
		let top = host.parent.clone();

		host.prompt(&top, "Lead").await;

		let middle = host.start("Middle").await;
		host.until_ready(&middle).await;

		let bottom = host.start_under(&middle, "Bottom").await;
		host.until_ready(&bottom).await;

		return Self { host, top, middle, bottom };
	}
}

impl ToolHost {
	async fn delete(&mut self, session: &SessionIdentifier) {
		let result = self.client.delete(session).await.expect("the session is deleted");

		assert_eq!(result, json!({ "outcome": "deleted" }));
	}

	/// The sessions of the index.
	fn listed(&self) -> BTreeSet<SessionIdentifier> {
		return self
			.fixture
			.sessions
			.list()
			.sessions
			.into_iter()
			.map(|session| return session.identifier)
			.collect();
	}

	/// The tables of the database that name `session` in any column.
	fn tables_with(&self, session: &SessionIdentifier) -> Vec<String> {
		let database = self.database();

		let columns: Vec<(String, String)> = database
			.prepare(
				"SELECT tables.name, columns.name FROM sqlite_schema AS tables, pragma_table_info(tables.name) AS columns
				WHERE tables.type = 'table'",
			)
			.expect("the schema reads")
			.query_map([], |row| return Ok((row.get(0)?, row.get(1)?)))
			.expect("the schema reads")
			.collect::<Result<_, _>>()
			.expect("the schema reads");

		return columns
			.into_iter()
			.filter(|(table, column)| {
				let query = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE {column} = ?1)");

				return database
					.query_row(&query, [session.as_str()], |row| return row.get(0))
					.expect("the table reads");
			})
			.map(|(table, _)| return table)
			.collect();
	}
}

/// Makes the database keep one session until it drops.
struct Kept {
	database: Connection,
}

impl Kept {
	fn new(host: &ToolHost, session: &SessionIdentifier) -> Self {
		let database = host.database();

		database
			.execute_batch(&format!(
				"CREATE TRIGGER kept BEFORE DELETE ON sessions WHEN OLD.identifier = '{session}'
				BEGIN SELECT RAISE(ABORT, 'a test'); END"
			))
			.expect("the trigger is made");

		return Self { database };
	}
}

impl Drop for Kept {
	fn drop(&mut self) {
		self.database.execute_batch("DROP TRIGGER kept").expect("the trigger goes");
	}
}

#[tokio::test]
async fn a_deleted_session_goes_with_all_under_it_and_nothing_is_left_of_them() {
	let Levels { mut host, top, middle, bottom } = Levels::new().await;
	let other = host.client.create("first").await.identifier;
	let mut index = host.fixture.client().await;

	assert!(host.message(&middle, "And this").await, "a prompt waits there");
	index.subscribe_from(INDEX_TOPIC, None).await;
	host.delete(&top).await;

	for session in [&top, &middle, &bottom] {
		assert!(!host.fixture.sessions.has_agent(session));
		assert_eq!(host.tables_with(session), Vec::<String>::new());
	}

	assert_eq!(host.listed(), BTreeSet::from([other.clone()]));

	let mut removed = Vec::new();

	while removed.len() < 3 {
		if let Update::IndexSessionRemoved(update) = index.next_update().await {
			removed.push(update.session);
		}
	}

	assert_eq!(removed, [bottom, middle, top.clone()], "no client sees one without its parent");

	let again = host.client.delete(&top).await.expect_err("it is gone");

	assert_eq!(again.code, error_code::SESSION_NOT_FOUND);
	assert_eq!(host.reports(), Vec::<String>::new());

	host.fixture.restart().await;
	assert_eq!(host.listed(), BTreeSet::from([other]));
}

#[tokio::test]
async fn the_host_says_what_goes_and_deletes_nothing_that_the_person_did_not_agree_to() {
	let Levels { mut host, top, middle, bottom } = Levels::new().await;

	host.finish(&bottom).await;
	host.until_rest(&bottom).await;

	let actual = SessionDeletion { works: true, started: 2, started_working: 1 };
	let less = [
		None,
		Some(SessionDeletion { works: false, ..actual }),
		Some(SessionDeletion { started: 1, ..actual }),
		Some(SessionDeletion { started_working: 0, ..actual }),
	];

	for agreed in less {
		let mut parameters = json!({ "session": top });

		if let Some(agreed) = agreed {
			parameters["agreed"] = json!(agreed);
		}

		let refused = host.client.call("session/delete", &parameters).await.expect_err("it is more");

		let Some(SessionDeleteError::DeletionNotAgreed(reason)) = SessionDeleteError::from_error_object(&refused)
		else {
			panic!("{refused:?}");
		};

		assert_eq!(reason.deletion, actual, "{agreed:?}");
	}

	assert_eq!(host.listed().len(), 3);
	assert_eq!(host.details(&middle).state, SessionState::Working, "its agent goes on");

	host.client
		.call("session/delete", &json!({ "session": top, "agreed": actual }))
		.await
		.expect("the person agreed to all of it");

	assert_eq!(host.listed().len(), 0);
}

#[tokio::test]
async fn a_parent_that_waits_hears_once_that_the_person_deleted_the_session() {
	let Levels { mut host, top, middle, .. } = Levels::new().await;
	let sibling = host.start("Sibling").await;

	host.finish(&top).await;
	host.until_rest(&top).await;
	host.delete(&middle).await;

	let [news] = host.until_reports_of("Middle", 1).await.try_into().expect("one report");

	assert!(news.contains(NEWS), "{news}");

	let messages = letters(&host.snapshot(&top).await);
	let [(senders, _)] = messages.as_slice() else {
		panic!("the parent was woken once: {messages:?}");
	};

	assert_eq!((&senders[0].session, &senders[0].purpose, &senders[0].turn), (&middle, &SenderPurpose::Report, &None));
	assert_eq!(host.tables_with(&middle), Vec::<String>::new(), "the parent heard of it");

	// It still waits for the other one, and hears of that as before.
	host.finish(&sibling).await;
	host.finish(&top).await;
	host.until_report_of("Sibling").await;
	host.finish(&top).await;
	host.until_rest(&top).await;

	assert_eq!(host.reports_of("Middle").len(), 1);
	assert_eq!(host.listed(), BTreeSet::from([top, sibling]));
}

#[tokio::test]
async fn a_parent_that_heard_all_hears_nothing_more() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	host.finish(&started).await;
	host.until_report_of("Task").await;
	host.finish(&parent).await;
	host.until_rest(&parent).await;
	host.delete(&started).await;

	assert_eq!(host.details(&parent).state, SessionState::Active);
	assert_eq!(host.reports().len(), 1);
	assert!(host.snapshot(&parent).await.queue.is_default());
}

/// The parent works, so the news waits, and the host crashes before it goes.
#[tokio::test]
async fn a_crash_keeps_the_news_of_a_deleted_session_and_repeats_none() {
	let Levels { mut host, top, middle, .. } = Levels::new().await;

	host.delete(&middle).await;

	assert_eq!(host.waiting().await, (vec![middle.clone()], None));
	assert_eq!(host.crash().await, 0);
	assert_eq!(host.listed(), BTreeSet::from([top.clone()]));
	assert!(host.details(&top).queue_paused, "the index says it before anything reads the queue");
	assert_eq!(host.waiting().await, (vec![middle.clone()], Some(QueuePause::HostStopped)));

	host.call("queue/continue", &top).await;

	assert!(host.until_report_of("Middle").await.contains(NEWS));
	assert_eq!(host.crash().await, 1);
	assert_eq!(host.waiting().await.0, []);
	assert_eq!(host.tables_with(&middle), Vec::<String>::new());
}

#[tokio::test]
async fn a_settled_parent_hears_of_a_deleted_session_when_it_comes_back() {
	let Levels { mut host, top, middle, .. } = Levels::new().await;

	host.finish(&top).await;
	host.until_rest(&top).await;
	host.call("session/settle", &top).await;
	host.delete(&middle).await;

	host.wait_until("the end", |host| return host.details(&top).state != SessionState::Active)
		.await;

	// It wakes for the news and settles after that turn, or it settled before.
	if host.details(&top).state == SessionState::Settled {
		host.call("session/bring_back", &top).await;
	}

	assert!(host.until_report_of("Middle").await.contains(NEWS));
}

/// The database keeps the lowest of three sessions, so none of them may go.
#[tokio::test]
async fn sessions_that_the_database_cannot_delete_stay_all_together() {
	let Levels { mut host, top, middle, bottom } = Levels::new().await;
	let kept = Kept::new(&host, &bottom);

	let failed = host.client.delete(&middle).await.expect_err("the database keeps one");

	assert_eq!(failed.code, error_code::INTERNAL_ERROR);
	assert_eq!(host.listed(), BTreeSet::from([top.clone(), middle.clone(), bottom.clone()]));
	assert_eq!(host.snapshot(&middle).await.details.identifier, middle);
	drop(kept);

	// What failed never happens later, and the session goes on when the person writes to it.
	host.prompt(&middle, "Go on after all").await;
	host.finish(&middle).await;
	assert_eq!(host.crash().await, 0);
	assert_eq!(host.listed().len(), 3);

	host.delete(&middle).await;
	assert_eq!(host.listed(), BTreeSet::from([top]));
}

/// Nothing of the session was saved for a while, and it must not come back or hold the
/// deletion up.
#[tokio::test]
async fn a_session_that_could_not_be_saved_can_be_deleted() {
	let Levels { mut host, top, middle, bottom } = Levels::new().await;

	host.database()
		.execute_batch(&format!(
			"CREATE TRIGGER failing BEFORE INSERT ON updates WHEN NEW.session = '{middle}'
			BEGIN SELECT RAISE(ABORT, 'a test'); END"
		))
		.expect("the trigger is made");

	host.finish(&middle).await;
	host.wait_until("the error", |host| return host.details(&middle).error.is_some())
		.await;
	host.delete(&middle).await;

	assert_eq!(host.tables_with(&bottom), Vec::<String>::new());
	assert_eq!(host.listed(), BTreeSet::from([top.clone()]));

	// The parent saves what it hears, so nothing that is kept of the other one is in the way.
	host.finish(&top).await;
	host.until_report_of("Middle").await;
	assert_eq!(host.details(&top).error, None);
}

#[tokio::test]
async fn a_session_that_cannot_be_read_can_be_deleted() {
	let Levels { mut host, top, middle, .. } = Levels::new().await;

	host.crash().await;
	let _unreadable = Unreadable::new(&host.fixture, &middle);
	host.delete(&middle).await;

	assert_eq!(host.listed(), BTreeSet::from([top]));
}

/// Somebody writes to a session while another one deletes it. No agent is left behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_agent_starts_for_a_session_that_goes() {
	const ROUNDS: u32 = 12;

	let mut host = ToolHost::new(&working_script()).await;

	for round in 0..ROUNDS {
		let session = host.client.create("first").await.identifier;
		let mut other = host.fixture.client().await;
		let written = session.clone();

		host.call("session/close", &session).await;

		let writing = tokio::spawn(async move {
			for _ in 0..round {
				tokio::task::yield_now().await;
			}

			// It is refused, or its turn ends with the session.
			let _ = other.prompt(&written, "Go on").await;
		});

		host.delete(&session).await;
		writing.await.expect("the other client goes on");

		assert!(!host.fixture.sessions.has_agent(&session));
		assert_eq!(host.tables_with(&session), Vec::<String>::new());
	}

	assert_eq!(host.listed(), BTreeSet::from([host.parent.clone()]));
}
