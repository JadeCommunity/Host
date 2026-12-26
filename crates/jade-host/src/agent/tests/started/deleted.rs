//! A session that the person deletes while its agent works. It settles when its
//! turn ends, and neither a report nor its agent makes it go on.

use super::support::ToolHost;
use super::support::working_script;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::error_code;
use serde_json::json;

/// A parent that the person deletes in its turn. The session that it started works
/// on its brief, and another message waits there.
async fn host_with_a_deleted_parent() -> (ToolHost, SessionIdentifier) {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	assert!(host.message(&started, "And this").await);
	host.call("session/delete", &parent).await;

	return (host, started);
}

/// Finishes the turn of the started session, which is its last one.
async fn finish_started(host: &mut ToolHost, started: &SessionIdentifier) {
	host.finish(started).await;
	host.wait_until("the end", |host| return host.details(started).state == SessionState::Settled)
		.await;
}

/// Checks that the parent settled and stays so, also for the next host.
async fn check_quiet(mut host: ToolHost) {
	let parent = host.parent.clone();

	host.wait_until("the end", |host| {
		return host.details(&parent).state == SessionState::Settled && !host.fixture.sessions.has_agent(&parent);
	})
	.await;

	assert_eq!(host.reports(), Vec::<String>::new());
	assert_eq!(host.read_by_agents().len(), 2, "the message that waited went with the session that wrote it");
	assert!(host.snapshot(&parent).await.queue.is_default());

	host.fixture.restart().await;

	assert!(host.snapshot(&parent).await.queue.is_default(), "no report waits in the database");
	assert!(!host.details(&parent).queue_paused);
}

#[tokio::test]
async fn a_report_after_the_last_turn_of_a_deleted_session_does_not_wake_it() {
	let (mut host, started) = host_with_a_deleted_parent().await;
	let parent = host.parent.clone();

	host.finish(&parent).await;

	assert_eq!(host.details(&parent).state, SessionState::Settled, "the other one still works");

	finish_started(&mut host, &started).await;
	check_quiet(host).await;
}

#[tokio::test]
async fn a_report_that_comes_in_the_last_turn_of_a_deleted_session_starts_no_other() {
	let (mut host, started) = host_with_a_deleted_parent().await;
	let parent = host.parent.clone();

	finish_started(&mut host, &started).await;
	host.finish(&parent).await;
	check_quiet(host).await;
}

#[tokio::test]
async fn the_agent_of_a_deleted_session_starts_nothing_more_and_gets_no_message() {
	let (mut host, started) = host_with_a_deleted_parent().await;
	let parent = host.parent.clone();

	let calls = [
		("start", json!({ "title": "Another", "brief": "Do it" })),
		("message", json!({ "session": started, "text": "Go on" })),
	];

	for (tool, parameters) in calls {
		let refused = host.tool(&parent, tool, parameters).await.expect_err("the person deleted it");

		assert_eq!(refused.code, error_code::CALLER_NOT_FOUND, "{tool}");
	}

	let refused = host
		.tool(&started, "message", json!({ "text": "Which one?" }))
		.await
		.expect_err("nobody reads it");

	assert_eq!(refused.code, error_code::CALLER_NOT_FOUND, "it is deleted too");
	assert_eq!(host.fixture.sessions.list().sessions.len(), 2);
}

#[tokio::test]
async fn a_deleted_session_that_the_person_writes_to_hears_of_others_again() {
	let (mut host, _) = host_with_a_deleted_parent().await;
	let parent = host.parent.clone();

	host.finish(&parent).await;
	host.prompt(&parent, "Go on after all").await;
	host.client.subscribe(&parent).await;

	let another = host.start("Another").await;

	host.finish(&another).await;
	host.finish(&parent).await;

	let reports = host.until_reported(1).await;

	assert!(reports[0].contains("\"Another\""), "{reports:?}");
}
