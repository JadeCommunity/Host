//! The agent of a session that settles (T-0200). It takes memory and has nothing
//! more to do, so it ends, and the next prompt starts another.

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::script::sets_message;
use super::script::text;
use super::script::texts_of;
use super::script::turns;
use super::support::Client;
use super::support::Fixture;
use crate::test_support::background_process;
use crate::test_support::wait_until_gone;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

/// The file in the folder of the project with the process of the last agent.
const PROCESS: &str = "agent.process";

/// An agent that says which process it is, and answers each prompt.
fn script() -> Value {
	return json!({
		"start": [{ "processFile": PROCESS }, print(&json!({ "type": "session", "identifier": "agent-1" }))],
		"prompt": [text("answer"), done("turnEnded")],
	});
}

async fn call(client: &mut Client, method: &str, session: &SessionIdentifier) {
	client
		.call(method, &json!({ "session": session }))
		.await
		.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
}

/// A session that answered one prompt.
async fn answered(fixture: &Fixture, client: &mut Client) -> Session {
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Hi").await.expect("the prompt is sent");
	client.updates_until(ends_turn).await;
	assert!(fixture.sessions.has_agent(&session.identifier), "the agent waits for the next prompt");

	return session;
}

#[tokio::test]
async fn the_agent_of_a_session_that_settles_or_is_deleted_ends_and_the_next_prompt_resumes_it() {
	for method in ["session/settle", "session/delete"] {
		let fixture = Fixture::new(&script());
		let mut client = fixture.client().await;
		let session = answered(&fixture, &mut client).await.identifier;

		call(&mut client, method, &session).await;
		wait_until_gone(background_process(&fixture.folder("first").join(PROCESS))).await;

		let details = fixture.sessions.open(&session).expect("the session stays");

		assert_eq!((details.state, details.error), (SessionState::Settled, None), "{method}");

		client.prompt(&session, "Again").await.expect("the prompt starts the agent");

		let updates = client.updates_until(ends_turn).await;

		assert_eq!(texts_of(&updates, "resumed"), ["resumed agent-1"], "{method}");
	}
}

#[tokio::test]
async fn the_agent_of_a_session_that_settles_in_a_turn_ends_after_the_turn() {
	let mut script = script();
	script["prompt"] = json!([print(&json!({ "type": "ask" }))]);
	script["answer"] = json!([done("turnEnded")]);

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client.prompt(&session, "Hi").await.expect("the prompt is sent");
	call(&mut client, "session/settle", &session).await;
	assert!(fixture.sessions.has_agent(&session), "the turn runs");

	client
		.updates_until(|update| {
			return matches!(update, Update::SessionPermissionRequest(_));
		})
		.await;

	let answer = json!({ "session": session, "request": "request", "option": "allow" });
	client.call("permission/answer", &answer).await.expect("the answer is taken");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(turns(&updates).last(), Some(&(TurnState::Idle, Some(StopReason::TurnEnded))));
	wait_until_gone(background_process(&fixture.folder("first").join(PROCESS))).await;
}

#[tokio::test]
async fn a_settled_session_keeps_the_agent_that_a_change_of_an_option_started() {
	let options = json!({ "type": "options", "model": "small" });
	let changed = json!({ "type": "options", "model": "large" });
	let mut script = script();
	script["start"] = json!([{ "processFile": PROCESS }, print(&options)]);
	script["configure"] = json!([print(&changed), text("changed")]);

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = answered(&fixture, &mut client).await.identifier;

	call(&mut client, "session/settle", &session).await;
	wait_until_gone(background_process(&fixture.folder("first").join(PROCESS))).await;

	let change = json!({ "session": session, "option": "model", "value": { "type": "select", "value": "large" } });

	client
		.call("session/set_config_option", &change)
		.await
		.expect("the option changes");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;
	assert!(fixture.sessions.has_agent(&session), "the person may write the next prompt");

	call(&mut client, "session/settle", &session).await;
	wait_until_gone(background_process(&fixture.folder("first").join(PROCESS))).await;
}

/// The person settles a session and writes to it at once, while its agent is
/// about to end or ends. The prompt is never refused, and no two agents run.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_prompt_that_comes_while_the_agent_leaves_goes_to_the_next_one() {
	const ROUNDS: u32 = 12;

	let fixture = Fixture::new(&script());
	let mut client = fixture.client().await;
	let session = answered(&fixture, &mut client).await.identifier;

	for round in 0..ROUNDS {
		let sessions = fixture.sessions.clone();
		let settled = session.clone();

		let settling = tokio::spawn(async move { return sessions.settle(&settled) });

		for _ in 0..round {
			tokio::task::yield_now().await;
		}

		client.prompt(&session, "Again").await.expect("the prompt is taken");
		settling.await.expect("the task ends").expect("the session settles");

		let updates = client.updates_until(ends_turn).await;

		assert_eq!(turns(&updates).last(), Some(&(TurnState::Idle, Some(StopReason::TurnEnded))));
	}
}
