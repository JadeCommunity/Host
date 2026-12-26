//! Sessions that start in the permission mode that the person picked from the
//! agent's list (T-0152, D-0142).

use super::script::done;
use super::script::ends_turn;
use super::script::error_of;
use super::script::print;
use super::script::texts_of;
use super::support::AGENT;
use super::support::Client;
use super::support::Fixture;
use jade_protocol::ErrorObject;
use jade_protocol::Session;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// A script whose agent offers the modes `ask` and `plan`, takes the steps
/// `start`, and answers a prompt with the line that it read.
fn script(start: &Value) -> Value {
	let modes = json!([{ "value": "ask", "name": "Ask" }, { "value": "plan", "name": "Plan" }]);
	let offer = print(&json!({ "type": "models", "models": [], "modes": modes, "defaultMode": "ask" }));

	return json!({ "models": [offer], "start": start, "prompt": ["echo", done("endTurn")] });
}

/// A fixture that follows `script`, once its list of agents has the modes.
async fn fixture(script: &Value) -> (Fixture, Client) {
	let fixture = Fixture::new(script);
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	client
		.updates_until(|update| return matches!(update, Update::Agent(agent) if !agent.modes.is_empty()))
		.await;

	return (fixture, client);
}

/// Creates a session of the agent `agent` in `mode`.
async fn create(client: &mut Client, agent: &str, mode: &str) -> Result<Session, ErrorObject> {
	let session = client
		.call("session/create", &json!({ "project": "first", "agent": agent, "mode": mode }))
		.await?;

	return Ok(serde_json::from_value(session).expect("a session"));
}

/// The lines that the agent of `session` read up to the end of its first turn,
/// in order: the reply of the turn holds each of them.
async fn lines_of_first_turn(client: &mut Client, session: &Session) -> Vec<Value> {
	client.subscribe(&session.identifier).await;
	client.prompt(&session.identifier, "Hello").await.expect("the prompt starts");

	let updates = client.updates_until(ends_turn).await;
	let reply = texts_of(&updates, "reply-0").pop().expect("the agent echoed what it read");

	return serde_json::Deserializer::from_str(&reply)
		.into_iter::<Value>()
		.map(|line| return line.expect("the agent read lines of JSON"))
		.collect();
}

fn assert_not_offered(error: &ErrorObject, agent: &str, mode: &str) {
	assert_eq!(error.code, error_code::MODE_NOT_OFFERED, "{error:?}");
	assert_eq!(error.data, Some(json!({ "reason": "modeNotOffered", "agent": agent, "mode": mode })));
}

#[tokio::test]
async fn agent_modes_create_gives_the_agent_the_picked_mode_before_the_first_prompt() {
	let (_fixture, mut client) = fixture(&script(&json!(["echo"]))).await;

	let session = create(&mut client, AGENT, "plan").await.expect("the agent offers the mode");
	let lines = lines_of_first_turn(&mut client, &session).await;
	let kinds: Vec<&Value> = lines.iter().map(|line| return &line["type"]).collect();

	assert_eq!(kinds, ["start", "prompt"]);
	assert_eq!(lines[0]["mode"], "plan");
}

#[tokio::test]
async fn agent_modes_create_without_a_mode_leaves_it_to_the_agent() {
	let (_fixture, mut client) = fixture(&script(&json!(["echo"]))).await;

	let session: Session = client
		.call_ok("session/create", &json!({ "project": "first", "agent": AGENT }))
		.await;

	let lines = lines_of_first_turn(&mut client, &session).await;

	assert_eq!(lines[0].get("mode"), None);
}

/// An agent that ends before it gave its options never ran in the mode, and
/// the first turn still must.
#[tokio::test]
async fn agent_modes_pick_holds_for_an_agent_that_starts_again_before_its_first_turn() {
	let (fixture, mut client) = fixture(&script(&json!([{ "exit": 1 }]))).await;

	let session = create(&mut client, AGENT, "plan").await.expect("the agent offers the mode");

	client.subscribe(&session.identifier).await;
	client.updates_until(|update| return error_of(update).is_some()).await;
	fixture.write_script(&script(&json!(["echo"])));

	let lines = lines_of_first_turn(&mut client, &session).await;

	assert_eq!(lines[0]["mode"], "plan");
}

/// The host ends before the agent gave its options, which would have the mode.
#[tokio::test]
async fn agent_modes_pick_holds_on_the_next_host() {
	let (mut fixture, mut client) = fixture(&script(&json!(["echo"]))).await;
	let session = create(&mut client, AGENT, "plan").await.expect("the agent offers the mode");

	let _crashed = fixture.crash_and_restart().await;
	let lines = lines_of_first_turn(&mut fixture.client().await, &session).await;

	assert_eq!(lines[0]["mode"], "plan");
}

#[tokio::test]
async fn agent_modes_create_refuses_a_mode_that_the_agent_does_not_offer() {
	let (fixture, mut client) = fixture(&script(&json!(["echo"]))).await;

	let error = create(&mut client, AGENT, "bypass")
		.await
		.expect_err("the agent does not offer the mode");

	assert_not_offered(&error, AGENT, "bypass");
	assert_eq!(fixture.sessions.list().sessions, []);
}

#[tokio::test]
async fn agent_modes_create_refuses_any_mode_of_an_agent_without_modes() {
	let fixture = Fixture::new(&json!({ "models": [print(&json!({ "type": "models", "models": [] }))] }));
	let mut client = fixture.client().await;

	fixture.statuses.refresh().await;

	let error = create(&mut client, AGENT, "plan").await.expect_err("the agent has no modes");

	assert_not_offered(&error, AGENT, "plan");
}
