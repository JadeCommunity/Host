//! The title that a session gets from its first prompt (T-0153).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::support::Client;
use super::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::Update;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;

/// Prints the title of the session, as an agent that names it.
fn names(title: &str) -> Value {
	return print(&json!({ "type": "title", "title": title }));
}

/// The titles that `updates` give, in order.
fn titles(updates: &[Update]) -> Vec<&str> {
	return updates
		.iter()
		.filter_map(|update| {
			return match update {
				Update::SessionDetails(details) => details.title.as_deref(),
				_ => None,
			};
		})
		.collect();
}

/// Sends `text` as a prompt and returns the updates of its turn.
async fn turn(client: &mut Client, session: &SessionIdentifier, text: &str) -> Vec<Update> {
	client.prompt(session, text).await.expect("the prompt is sent");

	return client.updates_until(ends_turn).await;
}

/// `session` as the index of the host has it.
fn in_index(fixture: &Fixture, session: &SessionIdentifier) -> Session {
	return fixture
		.sessions
		.list()
		.sessions
		.into_iter()
		.find(|listed| return listed.identifier == *session)
		.expect("the index lists the session");
}

/// Sets the title of `session` in the database, behind the back of the host.
fn store_title(fixture: &Fixture, session: &SessionIdentifier, title: Option<&str>) {
	let path = fixture.session_folders().with_file_name(DATABASE_FILE_NAME);

	let changed = Connection::open(path)
		.expect("the database opens")
		.execute("UPDATE sessions SET title = ?2 WHERE identifier = ?1", (session.as_str(), title))
		.expect("the title is written");

	assert_eq!(changed, 1);
}

#[tokio::test]
async fn the_first_prompt_titles_a_session_for_every_client() {
	let fixture = Fixture::new(&json!({ "prompt": [done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let mut other = fixture.client().await;
	other.subscribe_from(INDEX_TOPIC, None).await;
	other.next_update().await;

	let first = turn(&mut client, &session.identifier, "\n# Fix the list\nIt jumps.").await;
	let second = turn(&mut client, &session.identifier, "Now the header").await;

	let titled = |update: &Update| {
		return matches!(update, Update::IndexSession(session) if session.title.as_deref() == Some("Fix the list"));
	};

	other.updates_until(titled).await;

	assert_eq!(session.title, None);
	assert_eq!(titles(&first), ["Fix the list"]);
	assert_eq!(titles(&second), Vec::<&str>::new());
	assert_eq!(in_index(&fixture, &session.identifier).title.as_deref(), Some("Fix the list"));
}

#[tokio::test]
async fn a_prompt_that_says_nothing_leaves_the_title_to_the_next_one() {
	let fixture = Fixture::new(&json!({ "prompt": [done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let first = turn(&mut client, &session.identifier, "👍").await;
	let second = turn(&mut client, &session.identifier, "Fix the list").await;

	assert_eq!(titles(&first), Vec::<&str>::new());
	assert_eq!(titles(&second), ["Fix the list"]);
}

#[tokio::test]
async fn a_title_of_the_agent_takes_the_place_of_the_one_of_the_prompt() {
	let fixture = Fixture::new(&json!({ "prompt": [names("The jumping list"), done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let first = turn(&mut client, &session.identifier, "Fix the list").await;

	fixture.write_script(&json!({ "prompt": [done("turnEnded")] }));
	let _: Value = client.call_ok("session/close", &json!({ "session": session.identifier })).await;

	let second = turn(&mut client, &session.identifier, "Now the header").await;

	assert_eq!(titles(&first), ["Fix the list", "The jumping list"]);
	assert_eq!(titles(&second), Vec::<&str>::new());
	assert_eq!(in_index(&fixture, &session.identifier).title.as_deref(), Some("The jumping list"));
}

#[tokio::test]
async fn a_title_that_the_agent_gave_before_the_first_prompt_stays() {
	let fixture = Fixture::new(&json!({ "start": [names("Named")], "prompt": [done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client
		.updates_until(|update| return !titles(std::slice::from_ref(update)).is_empty())
		.await;

	let updates = turn(&mut client, &session.identifier, "Fix the list").await;

	assert_eq!(titles(&updates), Vec::<&str>::new());
	assert_eq!(in_index(&fixture, &session.identifier).title.as_deref(), Some("Named"));
}

#[tokio::test]
async fn a_blank_title_of_the_agent_keeps_the_one_of_the_prompt() {
	let fixture = Fixture::new(&json!({ "prompt": [names(""), names(" \n"), done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let updates = turn(&mut client, &session.identifier, "Fix the list").await;

	assert_eq!(titles(&updates), ["Fix the list"]);
	assert_eq!(in_index(&fixture, &session.identifier).title.as_deref(), Some("Fix the list"));
}

#[tokio::test]
async fn an_untitled_session_of_an_earlier_host_gets_its_title_when_the_host_starts() {
	let mut fixture = Fixture::new(&json!({ "prompt": [done("turnEnded")] }));
	let mut client = fixture.client().await;

	let untitled = client.create("first").await.identifier;
	let named = client.create("first").await.identifier;
	let unused = client.create("first").await.identifier;

	for session in [&untitled, &named] {
		turn(&mut client, session, "Fix the list").await;
		turn(&mut client, session, "Now the header").await;
	}

	// The agents end first, so nothing saves the sessions again.
	for session in [&untitled, &named, &unused] {
		let _: Value = client.call_ok("session/close", &json!({ "session": session })).await;
	}

	store_title(&fixture, &untitled, None);
	store_title(&fixture, &named, Some("The jumping list"));

	let before = in_index(&fixture, &untitled);
	fixture.restart().await;
	let after = in_index(&fixture, &untitled);

	assert_eq!(after.title.as_deref(), Some("Fix the list"));
	assert_eq!(after.updated_at, before.updated_at, "a title does not move a session in the list");
	assert_eq!(in_index(&fixture, &named).title.as_deref(), Some("The jumping list"));
	assert_eq!(in_index(&fixture, &unused).title, None);
}
