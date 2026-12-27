//! The scenarios of T-0246, over the socket, with the scripted agent.

use crate::agent::tests::prompt_queue::support::QueuedSession;
use crate::agent::tests::prompt_queue::support::finishing;
use crate::agent::tests::prompt_queue::support::waiting;
use crate::agent::tests::script::ends_turn;
use crate::agent::tests::script::print;
use crate::agent::tests::script::turns;
use crate::agent::tests::started::support::ToolHost;
use crate::agent::tests::started::support::working_script;
use crate::agent::tests::support::AGENT;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use crate::test_support::assert_gone;
use crate::test_support::background_process;
use crate::test_support::within;
use jade_protocol::AgentState;
use jade_protocol::ErrorObject;
use jade_protocol::PluginSettings;
use jade_protocol::QueuePause;
use jade_protocol::SessionState;
use jade_protocol::SettingListResult;
use jade_protocol::SettingSource;
use jade_protocol::StopReason;
use jade_protocol::SwitchState;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;

const PLUGIN: &str = "scripted";

async fn switch(client: &mut Client, enabled: bool, ends_work: bool) -> Result<PluginSettings, ErrorObject> {
	let parameters = json!({ "plugin": PLUGIN, "enabled": enabled, "endsWork": ends_work });
	let settings = client.call("plugin/switch", &parameters).await?;

	return Ok(serde_json::from_value(settings).expect("the settings decode"));
}

/// Turns the plugin off, and whatever works with it.
async fn turn_off(client: &mut Client) {
	let settings = switch(client, false, true).await.expect("the plugin goes off");

	assert_eq!(settings.switch, Some(SwitchState { enabled: false, source: SettingSource::Client }));
}

async fn turn_on(client: &mut Client) {
	let settings = switch(client, true, false).await.expect("the plugin goes on");

	assert_eq!(settings.switch, Some(SwitchState { enabled: true, source: SettingSource::Default }));
}

/// The state of the scripted agent in the list of agents.
fn agent_state(fixture: &Fixture) -> Option<AgentState> {
	let agents = fixture.statuses.list().agents;

	return agents
		.into_iter()
		.find(|agent| return agent.identifier.as_str() == AGENT)
		.map(|agent| return agent.state);
}

async fn has_instance(fixture: &Fixture) -> bool {
	return fixture
		.plugins
		.plugin(PLUGIN)
		.expect("the plugin is loaded")
		.has_instance()
		.await;
}

fn assert_is_off(error: &ErrorObject) {
	assert_eq!(error.code, error_code::AGENT_NOT_READY, "{error:?}");
	assert_eq!(error.data.as_ref().map(|data| return data["state"].clone()), Some(json!("pluginOff")));
}

/// The number in the count of the sessions that an error carries.
fn count(error: &ErrorObject, kind: &str) -> Option<u64> {
	return error.data.as_ref()?["sessions"][kind].as_u64();
}

#[tokio::test]
async fn a_plugin_that_is_off_runs_nothing_and_goes_on_after_it() {
	let mut queue = QueuedSession::new(&finishing()).await;

	queue.fixture.statuses.refresh().await;
	assert_eq!(agent_state(&queue.fixture), Some(AgentState::Installed));

	turn_off(&mut queue.client).await;

	assert!(!queue.fixture.sessions.has_agent(&queue.session));
	assert!(!has_instance(&queue.fixture).await, "none of its code stays in memory");
	assert_eq!(agent_state(&queue.fixture), Some(AgentState::PluginOff));

	let prompt = json!([{ "type": "text", "text": "Hello" }]);
	let refused = queue.send(&prompt).await.expect_err("nobody writes in the session");
	let created = queue
		.client
		.call("session/create", &json!({ "agent": AGENT }))
		.await
		.expect_err("no session starts");

	assert_is_off(&refused);
	assert_is_off(&created);

	queue.fixture.statuses.refresh().await;

	assert_eq!(agent_state(&queue.fixture), Some(AgentState::PluginOff), "a refresh does not look for the agent");
	assert!(!has_instance(&queue.fixture).await);
	assert_eq!(queue.snapshot().await.details.error, None, "that it is off is no fault of the session");

	turn_on(&mut queue.client).await;

	assert_eq!(agent_state(&queue.fixture), Some(AgentState::Installed));

	queue.prompt("Hello").await;
	queue.until_asked().await;
	assert_eq!(queue.prompts_of_agents(), ["Hello"], "the agent got only what came after it");
}

#[tokio::test]
async fn a_session_that_waits_or_works_has_to_be_agreed_to() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &[]).await;

	let error = switch(&mut queue.client, false, false)
		.await
		.expect_err("a session waits for the person");

	assert_eq!(error.code, error_code::SESSIONS_WORKING);
	assert_eq!((count(&error, "waitingForPerson"), count(&error, "working")), (Some(1), Some(0)));
	assert!(queue.fixture.sessions.has_agent(&queue.session), "nothing changed");

	turn_off(&mut queue.client).await;

	let updates = queue.until(ends_turn).await;
	let snapshot = queue.snapshot().await;

	assert_eq!(turns(&updates).last(), Some(&(TurnState::Idle, Some(StopReason::Cancelled))));
	assert_eq!((snapshot.details.state, snapshot.details.waiting_for_person), (SessionState::Active, false));
	assert_eq!(snapshot.details.error, None);
}

#[tokio::test]
async fn the_process_of_an_agent_ends_with_what_it_started() {
	let files = tempfile::tempdir().expect("a temporary folder");
	let (agent, child) = (files.path().join("agent"), files.path().join("child"));
	let script = json!({ "prompt": [{ "processFile": agent }, { "background": child }] });

	let mut queue = QueuedSession::new(&script).await;

	queue.prompt("Work").await;

	let processes = [background_process(&agent), background_process(&child)];

	turn_off(&mut queue.client).await;

	for process in processes {
		assert_gone(process);
	}
}

#[tokio::test]
async fn a_queue_stays_through_a_restart_and_waits_until_the_person_goes_on() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["second", "third"]).await;

	turn_off(&mut queue.client).await;
	queue.fixture.restart().await;

	let snapshot = queue.follow_again().await;

	assert_eq!(waiting(&snapshot.queue), ["second", "third"]);
	assert!(snapshot.queue.paused.is_some());

	queue.fixture.statuses.refresh().await;
	assert_eq!(agent_state(&queue.fixture), Some(AgentState::PluginOff), "the choice holds after a restart");

	let refused = queue
		.call("queue/continue", json!({}))
		.await
		.expect_err("no agent takes the prompt");

	assert_is_off(&refused);
	assert_eq!(waiting(&queue.snapshot().await.queue), ["second", "third"]);

	turn_on(&mut queue.client).await;
	assert_eq!(queue.prompts_of_agents(), ["first"], "nothing goes by itself");

	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "second"]);
}

#[tokio::test]
async fn the_report_of_a_session_waits_for_a_parent_whose_plugin_is_off() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	// The parent rests and waits for the report, so only the other one has a turn to end.
	turn_off(&mut host.client).await;

	host.wait_until("the report", |host| return host.details(&started).state != SessionState::Working)
		.await;

	let snapshot = host.snapshot(&parent).await;

	assert_eq!(snapshot.queue.reports, [started]);
	assert_eq!(snapshot.queue.paused, Some(QueuePause::TurnNotFinished));
	assert_eq!(snapshot.details.error, None, "no agent was to start for it");

	turn_on(&mut host.client).await;
	host.call("queue/continue", &parent).await;

	let [report] = host.until_reported(1).await.try_into().expect("one report");

	assert!(report.contains("It was stopped by the person"), "{report}");
}

#[tokio::test]
async fn the_configuration_file_wins_and_no_client_changes_it() {
	let mut fixture = Fixture::new(&finishing());

	turn_off(&mut fixture.client().await).await;
	fixture.restart_with("[plugins.scripted]\nenabled = true\n").await;

	let mut client = fixture.client().await;
	let refused = switch(&mut client, false, true).await.expect_err("the file says it");

	assert_eq!(refused.code, error_code::SETTING_SET_IN_FILE);
	assert_eq!(refused.data.as_ref().map(|data| return data["key"].clone()), Some(json!("enabled")));

	fixture.statuses.refresh().await;
	assert_eq!(agent_state(&fixture), Some(AgentState::Installed));

	fixture.restart_with("").await;
	fixture.statuses.refresh().await;

	assert_eq!(agent_state(&fixture), Some(AgentState::PluginOff), "what the client chose is still there");
}

#[tokio::test]
async fn the_settings_stay_and_every_client_hears_of_the_switch() {
	let fixture = Fixture::new(&finishing());
	let mut client = fixture.client().await;
	let mut other = fixture.client().await;

	other.subscribe_from("settings", None).await;
	other.next_update().await;
	turn_off(&mut client).await;

	let Update::SettingsPlugin(told) = other.next_update().await else {
		panic!("the change reaches the subscribers");
	};

	let listed: SettingListResult = client.call_ok("setting/list", &json!({})).await;

	assert_eq!(told.switch.as_ref().map(|switch| return switch.enabled), Some(false));
	assert_eq!(listed.plugins, [told]);
	assert_eq!(listed.host.expect("the host has settings").switch, None);
}

#[tokio::test]
async fn two_clients_that_switch_at_once_leave_the_plugin_as_one_of_them_asked() {
	let (queue, _) = QueuedSession::with_prompts(&finishing(), &["second"]).await;
	let fixture = &queue.fixture;
	let (mut first, mut second) = (fixture.client().await, fixture.client().await);

	let (one, other) = tokio::join!(switch(&mut first, false, true), switch(&mut second, false, true));

	assert_eq!(one.expect("the plugin goes off"), other.expect("it is off already"));
	assert_eq!(agent_state(fixture), Some(AgentState::PluginOff));

	let (off, on) = tokio::join!(switch(&mut first, false, true), switch(&mut second, true, false));
	let is_on = fixture.plugins.plugin(PLUGIN).expect("the plugin is loaded").is_on();

	assert!(off.is_ok() && on.is_ok(), "{off:?} {on:?}");
	assert_eq!(agent_state(fixture) == Some(AgentState::Installed), is_on, "the agents agree with the plugin");
}

#[tokio::test]
async fn no_agent_is_left_when_the_plugin_goes_off_while_sessions_start() {
	const SESSIONS: usize = 8;

	let fixture = Fixture::new(&finishing());
	let mut switching = fixture.client().await;
	let mut clients = Vec::new();

	for _ in 0..SESSIONS {
		clients.push(fixture.client().await);
	}

	let creating = clients.into_iter().map(|mut client| {
		return tokio::spawn(async move {
			let session = client.call("session/create", &json!({ "agent": AGENT })).await?;
			let session = &session["identifier"];
			let prompt = json!([{ "type": "text", "text": "Go" }]);

			return client
				.call("session/prompt", &json!({ "session": session, "prompt": prompt }))
				.await;
		});
	});

	let creating: Vec<_> = creating.collect();

	// Some of the sessions have an agent by now, and some have not begun.
	tokio::time::sleep(Duration::from_millis(20)).await;
	turn_off(&mut switching).await;

	for session in creating {
		let _: Result<Value, ErrorObject> = session.await.expect("the client goes on");
	}

	for session in fixture.sessions.list().sessions {
		assert!(!fixture.sessions.has_agent(&session.identifier), "{session:?}");
		assert_ne!(session.state, SessionState::Working);
	}

	assert!(!has_instance(&fixture).await);
}

#[tokio::test]
async fn a_detection_that_runs_does_not_bring_the_plugin_back() {
	let script = json!({ "listModels": [print(&json!({ "type": "models", "models": [] }))] });
	let fixture = Fixture::with_extra_agent(&script, "slow-detection", Duration::from_millis(500));
	let mut client = fixture.client().await;

	let statuses = fixture.statuses.clone();
	let detecting = tokio::spawn(async move { return statuses.refresh().await });

	tokio::time::sleep(Duration::from_millis(100)).await;
	turn_off(&mut client).await;
	within(detecting).await.expect("the detection ends");

	assert!(
		fixture
			.statuses
			.list()
			.agents
			.iter()
			.all(|agent| return agent.state == AgentState::PluginOff && agent.version.is_none())
	);
	assert!(!has_instance(&fixture).await);
}
