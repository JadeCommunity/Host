//! The scenarios of T-0056: the lines that the diffs of a session added and
//! removed.

use super::support::TestHost;
use super::support::TestSession;
use super::support::diff;
use super::support::snapshot_of;
use crate::session_store::SessionStore;
use crate::socket::DEFAULT_RETENTION;
use jade_protocol::Update;

/// The lines of the session in the index, added then removed.
fn index_lines(host: &TestHost, session: &str) -> (u64, u64) {
	let listed = host.index.list();

	let entry = listed
		.sessions
		.iter()
		.find(|entry| return entry.identifier.as_str() == session)
		.expect("the index lists the session");

	return (entry.lines_added, entry.lines_removed);
}

fn snapshot_lines(session: &TestSession) -> (u64, u64) {
	let update = snapshot_update(&session.snapshot());
	let details = &snapshot_of(&update).details;

	return (details.lines_added, details.lines_removed);
}

fn snapshot_update(snapshot: &crate::socket::Snapshot) -> Update {
	return serde_json::from_str(snapshot.payload.text()).expect("the snapshot decodes");
}

#[tokio::test]
async fn a_diff_adds_lines() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("added");

	assert_eq!(index_lines(&host, "added"), (0, 0));

	session.publish(&diff("added", "diff-1", Some("old\n"), "one\ntwo\nthree\n"));

	assert_eq!(index_lines(&host, "added"), (3, 1));
	assert_eq!(snapshot_lines(&session), (3, 1));
}

#[tokio::test]
async fn a_diff_replaced_counts_once_with_its_latest_text() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("replaced");

	session.publish(&diff("replaced", "diff-1", None, "one\ntwo\nthree\n"));
	assert_eq!(index_lines(&host, "replaced"), (3, 0));

	session.publish(&diff("replaced", "diff-1", None, "one\ntwo\nthree\nfour\nfive\n"));

	assert_eq!(index_lines(&host, "replaced"), (5, 0), "5 added, not 8");
	assert_eq!(snapshot_lines(&session), (5, 0));
}

#[tokio::test]
async fn the_diffs_of_a_session_add_up() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("sum");

	session.publish(&diff("sum", "diff-1", None, "one\ntwo\n"));
	session.publish(&diff("sum", "diff-2", Some("a\nb\nc\n"), "a\nc\n"));

	assert_eq!(index_lines(&host, "sum"), (2, 1));
}

/// The host counts such a diff without comparing its texts. It counts it again
/// after a restart, and both counts have to be the same.
#[tokio::test]
async fn a_diff_that_is_too_long_to_compare_counts_the_same_at_every_start() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("long");

	let old: String = (0..60_000).map(|number| return format!("{number}\n")).collect();
	let new: String = (0..60_000).rev().map(|number| return format!("{number}\n")).collect();

	session.publish(&diff("long", "diff-1", Some(&format!("same\n{old}")), &format!("same\n{new}")));
	session.publish(&diff("long", "diff-2", None, "one\n"));

	assert_eq!(index_lines(&host, "long"), (60_001, 60_000));

	let store = std::sync::Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);

	restored.publish(&diff("long", "diff-1", None, "one\ntwo\n"));

	assert_eq!(snapshot_lines(&restored), (3, 0), "nothing of the long diff is left");
}

#[tokio::test]
async fn the_index_tells_subscribers_when_the_counts_change() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("told");
	let mut client = host.client().await;

	client.subscribe_from("index", None).await;
	client.next_numbered().await;

	session.publish(&diff("told", "diff-1", None, "one\n"));
	let changed = client.next_numbered().await;

	let Update::IndexSession(entry) = changed.payload else {
		panic!("expected an index update, got {:?}", changed.payload);
	};

	assert_eq!((entry.lines_added, entry.lines_removed), (1, 0));
}

#[tokio::test]
async fn a_host_that_restarted_keeps_the_counts() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("kept");

	session.publish(&diff("kept", "diff-1", None, "one\ntwo\n"));
	drop(session);

	let store = SessionStore::open(&host.database()).expect("the store opens again");
	let stored = store.sessions().expect("the sessions read");

	assert_eq!((stored[0].details.lines_added, stored[0].details.lines_removed), (2, 0));

	let restored = std::sync::Arc::new(store);
	let session = TestSession::restore(&restored, stored.into_iter().next().expect("one session"));

	session.publish(&diff("kept", "diff-1", None, "one\n"));

	assert_eq!(snapshot_lines(&session), (1, 0), "the diff that replaces one from before counts once");
}

#[test]
fn a_database_of_version_1_gains_the_counts() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	let connection = rusqlite::Connection::open(&path).expect("the file opens");

	connection
		.execute_batch(
			"CREATE TABLE sessions (
				identifier TEXT PRIMARY KEY NOT NULL, agent TEXT NOT NULL, agent_session TEXT,
				project TEXT NOT NULL, plugin TEXT NOT NULL, folder BLOB NOT NULL, title TEXT,
				state TEXT NOT NULL, error TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
			) STRICT;
			CREATE TABLE caches (
				session TEXT PRIMARY KEY NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
				sequence INTEGER NOT NULL, extras TEXT NOT NULL
			) STRICT;
			CREATE TABLE transcript_entries (
				session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
				position INTEGER NOT NULL, entry TEXT NOT NULL, PRIMARY KEY (session, position)
			) STRICT, WITHOUT ROWID;
			CREATE TABLE updates (
				session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
				sequence INTEGER NOT NULL, payload TEXT NOT NULL, PRIMARY KEY (session, sequence)
			) STRICT, WITHOUT ROWID;
			INSERT INTO sessions VALUES ('old', 'scripted', NULL, 'first', 'scripted', x'2f', NULL, 'active', NULL, 1, 1);
			PRAGMA user_version = 1;",
		)
		.expect("a version 1 database");

	drop(connection);

	let stored = SessionStore::open(&path)
		.expect("the store migrates")
		.sessions()
		.expect("the sessions read");

	assert_eq!(stored.len(), 1);
	assert_eq!((stored[0].details.lines_added, stored[0].details.lines_removed), (0, 0));
}
