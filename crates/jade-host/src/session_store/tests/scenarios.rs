//! The scenarios of T-0011 that need an agent, with the scripted plugin.

use super::support::messages;
use super::support::snapshot_of;
use crate::agent::tests::script::done;
use crate::agent::tests::script::ends_turn;
use crate::agent::tests::script::sets_message;
use crate::agent::tests::script::text;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::Session;
use jade_protocol::SessionDeleteOutcome;
use jade_protocol::SessionDeleteResult;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::SessionState;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// The state of `session` in the index.
async fn state_in_index(client: &mut Client, session: &SessionIdentifier) -> SessionState {
	return in_index(client, session).await.state;
}

/// `session` as the index has it.
async fn in_index(client: &mut Client, session: &SessionIdentifier) -> Session {
	let list: SessionListResult = client.call_ok("session/list", &json!({})).await;

	return list
		.sessions
		.into_iter()
		.find(|listed| return listed.identifier == *session)
		.expect("the index lists the session");
}

/// Calls a method that takes only a session.
async fn call(client: &mut Client, method: &str, session: &SessionIdentifier) {
	let _: Value = client.call_ok(method, &json!({ "session": session })).await;
}

/// A client that follows the index from now on.
async fn index_client(fixture: &Fixture) -> Client {
	let mut client = fixture.client().await;

	client.subscribe_from(INDEX_TOPIC, None).await;
	client.next_update().await;

	return client;
}

/// The state of the next session that the index tells, and whether it settles
/// after its turn.
async fn next_in_index(client: &mut Client) -> (SessionState, bool) {
	let Update::IndexSession(session) = client.next_update().await else {
		panic!("the index tells a session");
	};

	return (session.state, session.settles_after_turn);
}

/// Whether `update` changes the state of the session.
fn changes_state(update: &Update) -> bool {
	return matches!(update, Update::SessionDetails(details) if details.state.is_some());
}

/// A session whose turn runs until it is cancelled.
async fn session_with_a_turn(fixture: &Fixture) -> (Client, Session) {
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Work").await.expect("the prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	return (client, session);
}

fn working_script() -> Value {
	return json!({ "prompt": [text("working")], "cancel": [done("cancelled")] });
}

/// Creates a session and runs one turn, whose reply is `Hello`.
async fn session_with_a_reply(fixture: &Fixture) -> (Client, Session) {
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client
		.prompt(&session.identifier, "Say hello")
		.await
		.expect("the prompt is sent");
	client.updates_until(ends_turn).await;

	return (client, session);
}

fn hello_script() -> Value {
	return json!({ "prompt": [text("Hel"), text("lo"), done("turnEnded")] });
}

#[tokio::test]
async fn after_a_restart_the_transcript_comes_from_the_cache_and_no_agent_starts() {
	let mut fixture = Fixture::new(&hello_script());
	let (client, session) = session_with_a_reply(&fixture).await;
	drop(client);

	fixture.restart().await;

	let mut client = fixture.client().await;
	let opened: Session = client.call_ok("session/open", &json!({ "session": session.identifier })).await;
	let topic = format!("session/{}", session.identifier);
	let started = client.subscribe_from(&topic, None).await;
	let first = client.next_numbered().await;

	let snapshot = snapshot_of(&first.payload);
	let transcript = messages(&snapshot.transcript);

	assert_eq!(opened.state, SessionState::Active);
	assert!(started.latest_sequence > 0, "the topic goes on from the sequence before the restart");
	assert_eq!(first.sequence, started.latest_sequence);
	assert_eq!(transcript.get(1).map(|(_, text)| return text.as_str()), Some("Hello"), "{transcript:?}");
	assert_eq!(transcript.first().map(|(_, text)| return text.as_str()), Some("Say hello"));
	assert!(!fixture.sessions.has_agent(&session.identifier), "opening a session starts no agent");
}

#[tokio::test]
async fn deleting_a_session_whose_agent_keeps_its_history_settles_it() {
	let fixture = Fixture::new(&hello_script());
	let (mut client, session) = session_with_a_reply(&fixture).await;

	let parameters = json!({ "session": session.identifier });
	let deleted: SessionDeleteResult = client.call_ok("session/delete", &parameters).await;
	let state = state_in_index(&mut client, &session.identifier).await;

	// A client that did not follow the session, as one that opens it now.
	let mut reader = fixture.client().await;
	reader.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let first = reader.next_numbered().await;
	let snapshot = snapshot_of(&first.payload);

	assert_eq!(deleted.outcome, SessionDeleteOutcome::Settled, "Jade says the agent keeps its history");
	assert_eq!(state, SessionState::Settled);
	assert_eq!(snapshot.details.state, SessionState::Settled);

	let texts: Vec<_> = messages(&snapshot.transcript)
		.into_iter()
		.map(|(_, text)| return text)
		.collect();

	// The agent ends, and the scripted plugin can have added that it did.
	assert!(texts.starts_with(&["Say hello".to_owned(), "Hello".to_owned()]), "the cache stays: {texts:?}");
}

#[tokio::test]
async fn a_prompt_makes_a_settled_session_active_again() {
	let fixture = Fixture::new(&hello_script());
	let (mut client, session) = session_with_a_reply(&fixture).await;

	let _: Value = client
		.call_ok("session/settle", &json!({ "session": session.identifier }))
		.await;
	let settled = state_in_index(&mut client, &session.identifier).await;

	client.prompt(&session.identifier, "Again").await.expect("the prompt is sent");
	client.updates_until(ends_turn).await;
	client
		.updates_until(|update| return matches!(update, Update::SessionDetails(details) if details.state.is_some()))
		.await;

	assert_eq!(settled, SessionState::Settled);
	assert_eq!(state_in_index(&mut client, &session.identifier).await, SessionState::Active);
}

#[tokio::test]
async fn a_session_settled_during_a_turn_settles_when_the_turn_ends() {
	let fixture = Fixture::new(&json!({ "prompt": [text("working")], "cancel": [done("cancelled")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Work").await.expect("the prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	let _: Value = client
		.call_ok("session/settle", &json!({ "session": session.identifier }))
		.await;
	let during = state_in_index(&mut client, &session.identifier).await;

	let _: Value = client
		.call_ok("session/cancel", &json!({ "session": session.identifier }))
		.await;
	client.updates_until(ends_turn).await;
	client
		.updates_until(|update| return matches!(update, Update::SessionDetails(details) if details.state.is_some()))
		.await;

	assert_eq!(during, SessionState::Working);
	assert_eq!(state_in_index(&mut client, &session.identifier).await, SessionState::Settled);
}

#[tokio::test]
async fn a_settled_session_comes_back_for_every_client_without_a_prompt() {
	let mut fixture = Fixture::new(&hello_script());
	let (mut client, session) = session_with_a_reply(&fixture).await;
	client.updates_until(changes_state).await;

	call(&mut client, "session/close", &session.identifier).await;
	call(&mut client, "session/settle", &session.identifier).await;

	let mut others = [index_client(&fixture).await, index_client(&fixture).await];
	call(&mut client, "session/bring_back", &session.identifier).await;

	for other in &mut others {
		assert_eq!(next_in_index(other).await, (SessionState::Active, false));
	}

	assert!(!fixture.sessions.has_agent(&session.identifier), "no agent starts");

	drop((client, others));
	fixture.restart().await;

	let mut client = fixture.client().await;
	client.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let first = client.next_numbered().await;
	let snapshot = snapshot_of(&first.payload);
	let texts: Vec<_> = messages(&snapshot.transcript)
		.into_iter()
		.map(|(_, text)| return text)
		.collect();

	assert_eq!(snapshot.details.state, SessionState::Active, "the session stays active after a restart");
	assert_eq!(texts, ["Say hello", "Hello", "the agent exited with a signal"], "no prompt was sent");
}

#[tokio::test]
async fn every_client_learns_that_a_session_settles_when_its_turn_ends() {
	let fixture = Fixture::new(&working_script());
	let (mut client, session) = session_with_a_turn(&fixture).await;
	let mut others = [index_client(&fixture).await, index_client(&fixture).await];

	call(&mut client, "session/settle", &session.identifier).await;

	// Settling it again changes nothing, so no update tells it.
	call(&mut client, "session/settle", &session.identifier).await;

	for other in &mut others {
		assert_eq!(next_in_index(other).await, (SessionState::Working, true));
	}

	let mut late = fixture.client().await;
	late.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let first = late.next_numbered().await;
	assert!(snapshot_of(&first.payload).details.settles_after_turn, "the snapshot says it too");

	call(&mut client, "session/cancel", &session.identifier).await;

	for other in &mut others {
		assert_eq!(next_in_index(other).await, (SessionState::Settled, false), "both change in one update");
	}
}

#[tokio::test]
async fn a_session_brought_back_during_its_turn_stays_active_when_the_turn_ends() {
	let fixture = Fixture::new(&working_script());
	let (mut client, session) = session_with_a_turn(&fixture).await;

	call(&mut client, "session/settle", &session.identifier).await;
	call(&mut client, "session/bring_back", &session.identifier).await;

	let during = in_index(&mut client, &session.identifier).await;

	call(&mut client, "session/cancel", &session.identifier).await;
	client.updates_until(ends_turn).await;
	client.updates_until(changes_state).await;

	assert_eq!((during.state, during.settles_after_turn), (SessionState::Working, false));
	assert_eq!(state_in_index(&mut client, &session.identifier).await, SessionState::Active);
}

#[tokio::test]
async fn bringing_back_an_active_session_changes_nothing_and_an_unknown_one_fails() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let session = client.create("first").await;
	let before = in_index(&mut client, &session.identifier).await;

	call(&mut client, "session/bring_back", &session.identifier).await;

	let after = in_index(&mut client, &session.identifier).await;
	let error = client
		.call("session/bring_back", &json!({ "session": "nothing" }))
		.await
		.expect_err("no session has the identifier");

	assert_eq!(after, before);
	assert_eq!(error.code, error_code::SESSION_NOT_FOUND);
}
