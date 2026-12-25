use super::script::done;
use super::script::ends_turn;
use super::script::error_of;
use super::script::print;
use super::script::sets_message;
use super::script::text;
use super::script::texts_of;
use super::script::turns;
use super::support::Fixture;
use super::support::short_start_limit;
use crate::test_support::assert_gone;
use crate::test_support::background_process;
use crate::test_support::wait_until_gone;
use crate::test_support::within;
use jade_protocol::Session;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

/// The steps that write the process identifiers of the agent and of a process
/// that it leaves in the background, in the project's folder.
fn record_processes() -> [Value; 2] {
	return [json!({ "processFile": "agent.process" }), json!({ "background": "background.process" })];
}

#[tokio::test]
async fn an_agent_that_exits_in_a_turn_ends_it_and_the_next_prompt_resumes_the_session() {
	let script = json!({
		"start": [print(&json!({ "type": "session", "identifier": "agent-1" }))],
		"prompt": [text("partial"), json!({ "standardError": "the model went away" }), json!({ "exit": 3 })],
	});

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Go").await.expect("the prompt is sent");

	let updates = client.updates_until(|update| return error_of(update).is_some()).await;
	let error = updates.last().and_then(error_of).expect("the session shows an error");

	assert_eq!(texts_of(&updates, "exit"), ["the agent exited with the code 3"]);
	assert_eq!(turns(&updates), [(TurnState::Running, None), (TurnState::Idle, Some(StopReason::AgentExited))]);
	assert!(error.message.contains("exit code 3"), "{}", error.message);
	assert_eq!(error.standard_error, ["the model went away"]);

	let opened: Session = client.call_ok("session/open", &json!({ "session": session.identifier })).await;

	assert_eq!(opened.error.as_ref(), Some(error), "opening starts no agent, so the error stays");

	client
		.prompt(&session.identifier, "Again")
		.await
		.expect("the prompt starts the agent");

	let updates = client.updates_until(|update| return sets_message(update, "resumed")).await;
	let cleared = updates.iter().any(|update| {
		return matches!(update, Update::SessionDetails(details) if details.error == Some(None));
	});

	assert!(cleared, "the error clears when the agent starts again");
	assert_eq!(texts_of(&updates, "resumed"), ["resumed agent-1"]);
}

#[tokio::test]
async fn an_agent_that_never_answers_ends_at_the_start_limit() {
	let fixture = Fixture::with_options(&json!({ "start": record_processes() }), short_start_limit());
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let updates = client.updates_until(|update| return error_of(update).is_some()).await;
	let error = updates.last().and_then(error_of).expect("the session shows an error");

	assert!(error.message.contains("start limit of 0.5 seconds"), "{}", error.message);

	client.updates_until(|update| return sets_message(update, "exit")).await;

	let folder = fixture.folder("first");
	assert_gone(background_process(&folder.join("agent.process")));
	assert_gone(background_process(&folder.join("background.process")));

	let details = fixture.sessions.open(&session.identifier).expect("the session exists");

	assert_eq!(details.error.as_ref(), Some(error));
}

#[tokio::test]
async fn an_agent_that_the_plugin_stops_ends_without_an_error() {
	let fixture =
		Fixture::new(&json!({ "prompt": [text("Sign in first"), done("refused"), print(&json!({ "type": "stop" }))] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Hi").await.expect("the prompt is sent");

	let updates = client.updates_until(|update| return sets_message(update, "exit")).await;

	assert_eq!(turns(&updates), [(TurnState::Running, None), (TurnState::Idle, Some(StopReason::Refused))]);
	assert!(updates.iter().all(|update| return error_of(update).is_none()));
}

#[tokio::test]
async fn a_closed_session_ends_its_agent_and_the_next_prompt_starts_another() {
	let fixture = Fixture::new(&json!({ "start": record_processes() }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;
	let folder = fixture.folder("first");
	let agent = background_process(&folder.join("agent.process"));

	client
		.call("session/close", &json!({ "session": session.identifier }))
		.await
		.expect("the session closes");

	assert_gone(agent);
	assert!(!fixture.sessions.has_agent(&session.identifier));

	client
		.prompt(&session.identifier, "Hi")
		.await
		.expect("the prompt starts the agent again");

	assert!(fixture.sessions.has_agent(&session.identifier));
}

#[tokio::test]
async fn no_agent_is_left_when_the_host_stops() {
	let mut start: Vec<Value> = record_processes().into();
	start.push(print(&json!({ "type": "session", "identifier": "agent" })));

	let fixture = Fixture::new(&json!({ "start": start, "prompt": [text("working")] }));
	let mut client = fixture.client().await;
	let first = client.create("first").await;
	client.create("second").await;

	client.prompt(&first.identifier, "Work").await.expect("the prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	let processes: Vec<_> = ["first", "second"]
		.into_iter()
		.flat_map(|project| {
			let folder = fixture.folder(project);

			return [
				background_process(&folder.join("agent.process")),
				background_process(&folder.join("background.process")),
			];
		})
		.collect();

	within(fixture.sessions.shutdown()).await;

	for process in processes {
		assert_gone(process);
	}

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(turns(&updates).last(), Some(&(TurnState::Idle, Some(StopReason::HostStopped))));
}

#[tokio::test]
async fn a_turn_that_the_host_stopped_keeps_its_reason_when_the_driver_ends_it_again() {
	let fixture = Fixture::new(&json!({ "prompt": [text("working")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Work").await.expect("the prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	within(fixture.sessions.shutdown()).await;

	// The driver ends the turn as the agent exits, before it adds `exit`.
	let updates = client.updates_until(|update| return sets_message(update, "exit")).await;

	assert_eq!(turns(&updates), [(TurnState::Idle, Some(StopReason::HostStopped))]);
}

#[tokio::test]
async fn no_agent_is_left_when_the_sessions_of_the_host_drop() {
	let fixture = Fixture::new(&json!({ "start": record_processes() }));
	let mut client = fixture.client().await;
	client.create("first").await;

	let folder = fixture.folder("first");
	let processes =
		[background_process(&folder.join("agent.process")), background_process(&folder.join("background.process"))];

	drop(client);
	fixture.drop_host();

	// The tasks of the agents end them, so the test waits without blocking them.
	for process in processes {
		wait_until_gone(process).await;
	}
}

#[tokio::test]
async fn an_update_of_the_agent_session_names_its_session() {
	let fixture = Fixture::new(&json!({ "start": [print(&json!({ "type": "session", "identifier": "agent-7" }))] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client
		.updates_until(
			|update| return matches!(update, Update::SessionDetails(details) if details.agent_session.is_some()),
		)
		.await;

	let details = fixture.sessions.open(&session.identifier).expect("the session exists");

	assert_eq!(details.agent_session.map(|identifier| return identifier.0), Some("agent-7".to_owned()));
}
