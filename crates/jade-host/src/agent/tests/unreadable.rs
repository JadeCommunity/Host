//! A session that the database does not give (T-0226). Nothing takes the place of
//! what is there, everybody hears why, and it comes back without a restart.

use super::script::print;
use super::support::Client;
use super::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use jade_protocol::ErrorObject;
use jade_protocol::QueuedPrompt;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use jade_protocol::error_code;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::Value;
use serde_json::json;

/// Makes the reads of one session fail until it is mended. Its other tables can be
/// written all the while, and so can the other sessions.
pub struct Unreadable {
	database: Connection,
	session: SessionIdentifier,
	extras: String,
}

impl Unreadable {
	pub fn new(fixture: &Fixture, session: &SessionIdentifier) -> Self {
		let database =
			Connection::open(fixture.session_folders().with_file_name(DATABASE_FILE_NAME)).expect("the database opens");

		let extras = database
			.query_row("SELECT extras FROM caches WHERE session = ?1", [session.as_str()], |row| return row.get(0))
			.expect("the extras read");

		let unreadable = Self { database, session: session.clone(), extras };

		unreadable.write("not JSON");

		return unreadable;
	}

	/// The next read works again.
	pub fn mend(self) {
		self.write(&self.extras);
	}

	fn write(&self, extras: &str) {
		self.database
			.execute("UPDATE caches SET extras = ?2 WHERE session = ?1", params![self.session.as_str(), extras])
			.expect("the extras are written");
	}
}

/// Checks that `outcome` is the error that says that the session cannot be read.
pub fn assert_unread(what: &str, outcome: Result<Value, ErrorObject>) {
	let error = outcome.expect_err(what);

	assert_eq!(error.code, error_code::INTERNAL_ERROR, "{what}: {error:?}");
	assert!(error.message.starts_with("the host could not read the session \""), "{what}: {error:?}");
}

async fn snapshot(client: &mut Client, session: &SessionIdentifier) -> SessionSnapshot {
	client.subscribe_from(&format!("session/{session}"), None).await;

	let updates = client
		.updates_until(|update| return matches!(update, Update::SessionSnapshot(_)))
		.await;

	let Some(Update::SessionSnapshot(snapshot)) = updates.into_iter().next_back() else {
		unreachable!("the last update is the one that was waited for");
	};

	return *snapshot;
}

/// What the database has of a session.
fn stored(fixture: &Fixture, session: &SessionIdentifier) -> (Vec<TranscriptEntry>, Vec<QueuedPrompt>) {
	let path = fixture.session_folders().with_file_name(DATABASE_FILE_NAME);

	let cache = SessionStore::open(&path)
		.expect("the store opens")
		.cache(session)
		.expect("the session reads");

	return (cache.transcript, cache.queue);
}

/// A host that restarted, with a session that has a turn and a prompt that waits.
async fn host_with_a_conversation() -> (Fixture, SessionIdentifier) {
	let mut fixture = Fixture::new(&json!({
		"start": [print(&json!({ "type": "options", "model": "small" }))],
		"prompt": [],
	}));

	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client
		.updates_until(|update| return matches!(update, Update::SessionConfigurationOptions(_)))
		.await;

	client.prompt(&session, "First").await.expect("the turn starts");
	client.prompt(&session, "Second").await.expect("the prompt waits");
	fixture.restart().await;

	return (fixture, session);
}

#[tokio::test]
async fn a_session_that_cannot_be_read_says_so_and_keeps_its_conversation() {
	let (fixture, session) = host_with_a_conversation().await;
	let mut client = fixture.client().await;
	let before = stored(&fixture, &session);
	let unreadable = Unreadable::new(&fixture, &session);
	let topic = json!({ "topic": format!("session/{session}") });
	let message = json!({ "session": session, "message": "message" });
	let text = json!([{ "type": "text", "text": "Third" }]);
	let value = json!({ "type": "select", "value": "small" });

	assert_unread("subscribe", client.call(SUBSCRIBE_METHOD, &topic).await);

	for (method, parameters) in [
		("session/prompt", json!({ "session": session, "prompt": text })),
		("session/set_config_option", json!({ "session": session, "option": "model", "value": value })),
		("session/delete", json!({ "session": session })),
		("queue/continue", json!({ "session": session })),
		("queue/edit", json!({ "session": session, "message": "message", "content": text })),
		("queue/remove", message.clone()),
		("queue/move", message.clone()),
		("queue/send_now", message),
	] {
		assert_unread(method, client.call(method, &parameters).await);
	}

	let details = fixture.sessions.open(&session).expect("the session is in the index");

	assert!(!fixture.sessions.has_agent(&session));
	assert_eq!((details.state, details.error), (SessionState::Active, None));

	unreadable.mend();

	let read = snapshot(&mut client, &session).await;

	assert_eq!((read.transcript, read.queue.prompts), before);

	// It goes on where it was.
	client.prompt(&session, "Third").await.expect("the prompt is sent");

	let (transcript, queue) = stored(&fixture, &session);

	assert_eq!(transcript.len(), before.0.len() + 1);
	assert!(transcript.starts_with(&before.0));
	assert_eq!(queue, before.1);
}

/// The person can put it away, which needs nothing of the conversation.
#[tokio::test]
async fn a_session_that_cannot_be_read_settles_and_comes_back() {
	let (fixture, session) = host_with_a_conversation().await;
	let mut client = fixture.client().await;
	let before = stored(&fixture, &session);
	let unreadable = Unreadable::new(&fixture, &session);

	for (method, state) in [("session/settle", SessionState::Settled), ("session/bring_back", SessionState::Active)] {
		client
			.call(method, &json!({ "session": session }))
			.await
			.expect("the state changes");

		assert_eq!(fixture.sessions.open(&session).expect("the session is there").state, state);
	}

	unreadable.mend();

	assert_eq!(stored(&fixture, &session), before);
}
