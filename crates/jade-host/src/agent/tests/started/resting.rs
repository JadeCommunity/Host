//! What the host does with a started session after a while: one that rests gives
//! its process back, and the parent hears of one that waits for the person.

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::SessionOptions;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::support::Fixture;
use jade_protocol::SessionState;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn a_started_session_that_rests_gives_its_process_back_and_comes_back_with_the_next_message() {
	let options = SessionOptions { rest_limit: Duration::from_millis(300), ..SessionOptions::default() };
	let mut host = ToolHost::of(Fixture::with_options(&working_script(), options)).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	// It works for longer than it may rest.
	tokio::time::sleep(options.rest_limit * 2).await;
	assert!(host.fixture.sessions.has_agent(&started));

	host.finish(&started).await;
	host.until_reported(1).await;
	host.finish(&parent).await;
	host.wait_until("the end", |host| return !host.fixture.sessions.has_agent(&started))
		.await;

	assert_eq!((host.details(&started).state, host.details(&started).error), (SessionState::Active, None));
	assert!(host.fixture.sessions.has_agent(&parent), "a session of the person keeps its agent");

	host.message(&started, "Go on").await;
	host.finish(&started).await;

	let reports = host.until_reported(2).await;

	assert!(reports[1].contains(". It finished after "), "{reports:?}");
}

#[tokio::test]
async fn a_settled_session_gives_an_agent_back_that_a_change_of_an_option_started() {
	let options = SessionOptions { rest_limit: Duration::from_millis(300), ..SessionOptions::default() };
	let mut host = ToolHost::of(Fixture::with_options(&working_script(), options)).await;
	let parent = host.parent.clone();

	host.call("session/settle", &parent).await;
	host.wait_until("the end", |host| return !host.fixture.sessions.has_agent(&parent))
		.await;

	let value = json!({ "type": "select", "value": "large" });

	host.client
		.call("session/set_config_option", &json!({ "session": parent, "option": "model", "value": value }))
		.await
		.expect("the option changes");

	assert!(host.fixture.sessions.has_agent(&parent));
	host.wait_until("the end", |host| return !host.fixture.sessions.has_agent(&parent))
		.await;
}

#[tokio::test]
async fn the_parent_hears_once_of_a_session_that_waits_long_for_the_person() {
	let options = SessionOptions { waiting_notice: Duration::from_millis(200), ..SessionOptions::default() };
	let mut host = ToolHost::of(Fixture::with_options(&working_script(), options)).await;

	host.fixture.write_script(&json!({
		"prompt": [print(&json!({ "type": "ask", "detail": "touch x" }))],
		"answer": [done("turnEnded")],
	}));

	let started = host.start("Task").await;

	host.wait_until("the notice", |host| return host.read_by_agents().len() == 1)
		.await;
	tokio::time::sleep(options.waiting_notice * 3).await;

	let read = host.read_by_agents();

	assert_eq!(read.len(), 1, "once: {read:?}");
	assert!(
		read[0].starts_with(&format!("The session \"Task\" ({started}), which you started, has waited for the person"))
	);
	assert!(read[0].ends_with("\n\n> Run a command\n>\n> touch x"), "{}", read[0]);
}
