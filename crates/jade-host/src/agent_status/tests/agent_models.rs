//! The models of the agents, which the host lists after it detects them
//! (T-0078).

use crate::agent::tests::script::print;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::Agent;
use jade_protocol::AgentListResult;
use jade_protocol::AgentModel;
use jade_protocol::ConfigurationOptionChoice;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;

/// The models that the scripted agent lists, named after `name`: one with two
/// efforts and the agent's own default among them, and one with none.
fn models(name: &str) -> Vec<AgentModel> {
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
			value: format!("{name}-large"),
			name: format!("{name} large"),
			description: Some("The larger one".to_owned()),
			efforts: vec![effort("low"), effort("high")],
			default_effort: Some("high".to_owned()),
			images: None,
		},
		AgentModel {
			value: format!("{name}-small"),
			name: format!("{name} small"),
			description: None,
			efforts: Vec::new(),
			default_effort: None,
			images: None,
		},
	];
}

/// A script whose agent lists `models` after `delay` milliseconds.
fn listing(models: &[AgentModel], delay: u64) -> Value {
	return json!({ "models": [{ "sleep": delay }, print(&json!({ "type": "models", "models": models }))] });
}

/// The agent `identifier` of the list that `agent/list` returns.
async fn listed(client: &mut Client, identifier: &str) -> Agent {
	let list: AgentListResult = client.call_ok("agent/list", &json!({})).await;

	return list
		.agents
		.into_iter()
		.find(|agent| return agent.identifier.as_str() == identifier)
		.unwrap_or_else(|| panic!("the list has the agent {identifier}"));
}

/// Reads the updates of the topic `agents` until the agent `identifier` has
/// `expected`, and returns every update read.
async fn until_models(client: &mut Client, identifier: &str, expected: &[AgentModel]) -> Vec<Update> {
	return client
		.updates_until(|update| {
			return matches!(update, Update::Agent(agent) if agent.identifier.as_str() == identifier && agent.models == expected);
		})
		.await;
}

#[tokio::test]
async fn agent_models_reach_the_topic_after_the_detection() {
	let fixture = Fixture::new(&listing(&models("first"), 0));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	until_models(&mut client, "scripted", &models("first")).await;

	assert_eq!(listed(&mut client, "scripted").await.models, models("first"));
	assert_eq!(fixture.statuses.models(&jade_protocol::AgentIdentifier::new("scripted")), models("first"));
}

#[tokio::test]
async fn agent_models_carry_the_effort_that_the_agent_gives_when_the_person_picks_none() {
	let fixture = Fixture::new(&listing(&models("first"), 0));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	let defaults: Vec<Option<String>> = listed(&mut client, "scripted")
		.await
		.models
		.into_iter()
		.map(|model| return model.default_effort)
		.collect();

	assert_eq!(defaults, [Some("high".to_owned()), None]);
}

#[tokio::test]
async fn agent_models_do_not_hold_up_the_list_of_the_agents() {
	let fixture = Fixture::new(&listing(&models("first"), 3000));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	let list = fixture.statuses.refresh().await;

	let scripted = list.agents.iter().find(|agent| return agent.identifier.as_str() == "scripted");

	assert_eq!(scripted.map(|agent| return agent.models.len()), Some(0));
	assert_eq!(listed(&mut client, "scripted").await.models, []);

	until_models(&mut client, "scripted", &models("first")).await;
}

#[tokio::test]
async fn agent_models_stay_through_a_refresh_until_the_new_list_comes() {
	let fixture = Fixture::new(&listing(&models("first"), 0));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	fixture.write_script(&listing(&models("second"), 1000));
	let refreshed = fixture.statuses.refresh().await;

	let scripted = refreshed
		.agents
		.iter()
		.find(|agent| return agent.identifier.as_str() == "scripted");

	assert_eq!(scripted.map(|agent| return agent.models.clone()), Some(models("first")));

	let updates = until_models(&mut client, "scripted", &models("second")).await;
	let emptied = updates
		.iter()
		.any(|update| return matches!(update, Update::Agent(agent) if agent.models.is_empty()));

	assert!(!emptied, "the models never went away: {updates:?}");
}

#[tokio::test]
async fn agent_models_come_after_the_driver_asked_the_agent_for_more() {
	let more = |ask: &str| return print(&json!({ "type": "more", "ask": ask }));
	let offer = print(&json!({ "type": "models", "models": models("first") }));

	let fixture = Fixture::new(&json!({ "models": [more("one")], "one": [more("two")], "two": [offer] }));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	until_models(&mut client, "scripted", &models("first")).await;
}

#[tokio::test]
async fn agent_models_of_a_refresh_do_not_wait_for_a_listing_that_hangs() {
	let hangs = json!({ "models": [{ "processFile": "listing.pid" }, { "sleep": 3_600_000 }] });
	let fixture = Fixture::with_listing_limit(&hangs, Duration::from_hours(1));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	while !fixture.listing_folder().join("listing.pid").is_file() {
		tokio::time::sleep(Duration::from_millis(10)).await;
	}

	fixture.write_script(&listing(&models("second"), 0));
	fixture.statuses.refresh().await;

	until_models(&mut client, "scripted", &models("second")).await;
}

#[tokio::test]
async fn agent_models_go_away_when_the_agent_ends_without_listing_them() {
	let fixture = Fixture::new(&listing(&models("first"), 0));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	fixture.write_script(&json!({ "models": [{ "exit": 1 }] }));
	fixture.statuses.refresh().await;

	until_models(&mut client, "scripted", &[]).await;
}

#[tokio::test]
async fn agent_models_go_away_when_the_listing_takes_longer_than_its_limit() {
	let fixture = Fixture::with_listing_limit(&listing(&models("first"), 0), Duration::from_secs(1));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	fixture.write_script(&listing(&models("second"), 10_000));
	fixture.statuses.refresh().await;

	until_models(&mut client, "scripted", &[]).await;
}

#[tokio::test]
async fn agent_models_are_listed_only_for_an_installed_agent() {
	let fixture = Fixture::new(&listing(&models("first"), 0));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	let updates = until_models(&mut client, "scripted", &models("first")).await;

	for identifier in ["old", "signed-out", "absent"] {
		let listed_models = updates
			.iter()
			.any(|update| return matches!(update, Update::Agent(agent) if agent.identifier.as_str() == identifier && !agent.models.is_empty()));

		assert!(!listed_models, "{identifier} has no models: {updates:?}");
		assert_eq!(listed(&mut client, identifier).await.models, [], "{identifier}");
	}
}

#[tokio::test]
async fn agent_models_are_listed_in_a_folder_of_the_host_and_not_in_a_project() {
	let script = json!({ "models": [{ "processFile": "listing.pid" }, print(&json!({ "type": "models", "models": models("first") }))] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	assert!(fixture.listing_folder().join("listing.pid").is_file());
	assert!(!fixture.folder("first").join("listing.pid").exists());
}

#[tokio::test]
async fn agent_modes_reach_the_topic_with_the_default_and_go_away_with_the_listing() {
	let modes = json!([{ "value": "ask", "name": "Ask" }, { "value": "all", "name": "All", "unrestricted": true }]);
	let offer = json!({ "type": "models", "models": models("first"), "modes": modes, "defaultMode": "ask" });
	let fixture = Fixture::new(&json!({ "models": [print(&offer)] }));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;
	until_models(&mut client, "scripted", &models("first")).await;

	let agent = listed(&mut client, "scripted").await;

	assert_eq!(serde_json::to_value(&agent.modes).expect("the modes encode"), modes);
	assert_eq!(agent.default_mode.as_deref(), Some("ask"));

	fixture.write_script(&json!({ "models": [{ "exit": 1 }] }));

	let refreshed = fixture.statuses.refresh().await;
	let kept = refreshed
		.agents
		.iter()
		.find(|agent| return agent.identifier.as_str() == "scripted");

	assert_eq!(kept.map(|agent| return agent.modes.len()), Some(2), "the modes stay until the listing ends");

	until_models(&mut client, "scripted", &[]).await;

	let agent = listed(&mut client, "scripted").await;

	assert_eq!((agent.modes, agent.default_mode), (Vec::new(), None));
}
