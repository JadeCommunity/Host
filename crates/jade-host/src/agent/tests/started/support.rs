//! A session with others that its agent started.

use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::TurnState;
use jade_protocol::Update;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;

/// An agent that asks in each turn, so the turn runs until the test answers or
/// cancels it.
pub fn script() -> Value {
	return json!({
		"start": [print(&json!({ "type": "session", "identifier": "agent-1" }))],
		"prompt": [print(&json!({ "type": "ask" }))],
		"answer": [done("turnEnded")],
		"cancel": [done("cancelled")],
	});
}

/// A host with a session and two others that its agent started.
pub struct FamilyHost {
	pub fixture: Fixture,
	pub client: Client,
	pub parent: SessionIdentifier,
	pub started: [SessionIdentifier; 2],
}

impl FamilyHost {
	/// The database says who started whom, and the host that starts then reads it.
	pub async fn new() -> Self {
		let mut fixture = Fixture::new(&script());
		let mut client = fixture.client().await;

		let parent = client.create("first").await.identifier;
		let started = [client.create("first").await.identifier, client.create("first").await.identifier];

		let database = fixture.session_folders().with_file_name(DATABASE_FILE_NAME);
		let connection = Connection::open(database).expect("the database opens");

		for session in &started {
			connection
				.execute("UPDATE sessions SET parent = ?1 WHERE identifier = ?2", [parent.as_str(), session.as_str()])
				.expect("the parent is written");
		}

		drop(connection);
		fixture.restart().await;

		let mut client = fixture.client().await;

		for session in std::iter::once(&parent).chain(&started) {
			client.subscribe(session).await;
		}

		return Self { fixture, client, parent, started };
	}

	/// The session as the index has it.
	pub fn details(&self, session: &SessionIdentifier) -> Session {
		return self.fixture.sessions.open(session).expect("the session exists");
	}

	/// The state of the session, and whether it is to settle later.
	pub fn state(&self, session: &SessionIdentifier) -> (SessionState, bool) {
		let Session { state, settles_after_turn, .. } = self.details(session);

		return (state, settles_after_turn);
	}

	/// Calls a method that names only a session.
	pub async fn call(&mut self, method: &str, session: &SessionIdentifier) {
		self.client
			.call(method, &json!({ "session": session }))
			.await
			.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
	}

	/// Starts a turn, which runs until [`finish`](Self::finish) or a cancel.
	pub async fn work(&mut self, session: &SessionIdentifier) {
		self.client.prompt(session, "Work").await.expect("the prompt is sent");

		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session && details.waiting_for_person == Some(true)
				);
			})
			.await;
	}

	/// Lets the turn of the session finish.
	pub async fn finish(&mut self, session: &SessionIdentifier) {
		let answer = json!({ "session": session, "request": "request", "option": "allow" });

		self.client
			.call("permission/answer", &answer)
			.await
			.expect("the answer is taken");

		self.until_rest(session).await;
	}

	/// Waits until the turn of the session ended and nothing follows it.
	pub async fn until_rest(&mut self, session: &SessionIdentifier) {
		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session
							&& details.state.as_ref().is_some_and(|state| return *state != SessionState::Working)
				);
			})
			.await;
	}

	/// Waits until the session settled.
	pub async fn until_settled(&mut self, session: &SessionIdentifier) {
		if self.details(session).state == SessionState::Settled {
			return;
		}

		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session && details.state == Some(SessionState::Settled)
				);
			})
			.await;
	}

	/// Whether a turn runs in the session.
	pub fn works(&self, session: &SessionIdentifier) -> bool {
		return self.details(session).state == SessionState::Working;
	}
}

/// Whether `update` ends the turn of `session`.
pub fn ends_turn_of(update: &Update, session: &SessionIdentifier) -> bool {
	return matches!(update, Update::SessionTurn(turn) if turn.session == *session && turn.state == TurnState::Idle);
}
