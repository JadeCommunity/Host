//! Sessions that start on the model that the person picked from the agent's
//! list (T-0078, D-0101).

use super::script::print;
use super::script::sets_message;
use super::script::texts_of;
use super::support::AGENT;
use super::support::Client;
use super::support::Fixture;
use jade_protocol::AgentModel;
use jade_protocol::ConfigurationOptionChoice;
use jade_protocol::ErrorObject;
use jade_protocol::Session;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// The models that the scripted agent lists: one with two efforts, and one
/// with none.
fn models() -> Vec<AgentModel> {
	let effort = |value: &str| {
		return ConfigurationOptionChoice {
			value: value.to_owned(),
			name: value.to_owned(),
			description: None,
			unrestricted: false,
			images: None,
		};
	};

	return vec![
		AgentModel {
			value: "large".to_owned(),
			name: "Large".to_owned(),
			description: None,
			efforts: vec![effort("low"), effort("high")],
			default_effort: None,
			images: None,
		},
		AgentModel {
			value: "small".to_owned(),
			name: "Small".to_owned(),
			description: None,
			efforts: Vec::new(),
			default_effort: None,
			images: None,
		},
	];
}

/// A fixture whose agent lists [`models`] and echoes the start line that the
/// driver writes. `listed` says whether the test waits for the models.
async fn fixture(listed: bool) -> (Fixture, Client) {
	let script = json!({ "models": [print(&json!({ "type": "models", "models": models() }))], "start": ["echo"] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	if listed {
		client
			.updates_until(|update| return matches!(update, Update::Agent(agent) if agent.models == models()))
			.await;
	}

	return (fixture, client);
}

/// Creates a session of the scripted agent with `model` in the first project.
async fn create(client: &mut Client, model: &Value) -> Result<Session, ErrorObject> {
	let session = client
		.call("session/create", &json!({ "project": "first", "agent": AGENT, "model": model }))
		.await?;

	return Ok(serde_json::from_value(session).expect("a session"));
}

/// The start line that the agent of `session` read, as JSON.
async fn start_line(client: &mut Client, session: &Session) -> Value {
	client.subscribe(&session.identifier).await;

	let updates = client.updates_until(|update| return sets_message(update, "reply-0")).await;
	let line = texts_of(&updates, "reply-0").pop().expect("the agent echoed the start line");

	return serde_json::from_str(&line).expect("the agent read a line of JSON");
}

/// Checks that `error` refuses the model and the effort.
fn assert_not_offered(error: &ErrorObject, model: &str, effort: Option<&str>) {
	let data = error.data.as_ref().expect("the error has data");

	assert_eq!(error.code, error_code::MODEL_NOT_OFFERED, "{error:?}");
	assert_eq!(data["reason"], "modelNotOffered");
	assert_eq!(data["agent"], AGENT);
	assert_eq!(data["model"], model);
	assert_eq!(data.get("effort").and_then(Value::as_str), effort);
}

#[tokio::test]
async fn agent_models_create_starts_the_agent_on_the_picked_model_and_effort() {
	let (_fixture, mut client) = fixture(true).await;

	let session = create(&mut client, &json!({ "model": "large", "effort": "high" }))
		.await
		.expect("the agent offers the model");

	let line = start_line(&mut client, &session).await;

	assert_eq!(line["model"], json!({ "model": "large", "effort": "high" }));
}

/// The host ends before the agent gave its options, which would have the model.
#[tokio::test]
async fn agent_models_pick_holds_on_the_next_host() {
	let (mut fixture, mut client) = fixture(true).await;

	let session = create(&mut client, &json!({ "model": "large", "effort": "high" }))
		.await
		.expect("the agent offers the model");

	start_line(&mut client, &session).await;

	let _crashed = fixture.crash_and_restart().await;
	let mut client = fixture.client().await;

	client.prompt(&session.identifier, "Hello").await.expect("the prompt starts");

	let line = start_line(&mut client, &session).await;

	assert_eq!(line["model"], json!({ "model": "large", "effort": "high" }));
}

#[tokio::test]
async fn agent_models_create_without_an_effort_starts_the_agent_on_its_default_effort() {
	let (_fixture, mut client) = fixture(true).await;

	let session = create(&mut client, &json!({ "model": "small" }))
		.await
		.expect("the agent offers the model");

	let line = start_line(&mut client, &session).await;

	assert_eq!(line["model"], json!({ "model": "small", "effort": null }));
}

#[tokio::test]
async fn agent_models_create_without_a_model_starts_the_agent_on_its_default_model() {
	let (_fixture, mut client) = fixture(false).await;

	let session: Session = client
		.call_ok("session/create", &json!({ "project": "first", "agent": AGENT }))
		.await;

	let line = start_line(&mut client, &session).await;

	assert_eq!(line.get("model"), None);
}

#[tokio::test]
async fn agent_models_create_refuses_a_model_that_the_agent_does_not_offer() {
	let (fixture, mut client) = fixture(true).await;

	let error = create(&mut client, &json!({ "model": "huge" }))
		.await
		.expect_err("the agent does not offer the model");

	assert_not_offered(&error, "huge", None);
	assert_eq!(fixture.sessions.list().sessions, []);
}

#[tokio::test]
async fn agent_models_create_refuses_an_effort_that_the_model_does_not_have() {
	let (_fixture, mut client) = fixture(true).await;

	let error = create(&mut client, &json!({ "model": "small", "effort": "high" }))
		.await
		.expect_err("the model has no effort");

	assert_not_offered(&error, "small", Some("high"));
}

#[tokio::test]
async fn agent_models_create_refuses_a_model_before_the_agent_listed_its_models() {
	let fixture = Fixture::new(&json!({ "start": ["echo"] }));
	let mut client = fixture.client().await;

	fixture.statuses.refresh().await;

	let error = create(&mut client, &json!({ "model": "large" }))
		.await
		.expect_err("the list has no models");

	assert_not_offered(&error, "large", None);
}
