//! What settling, deleting and stopping do to the prompts that wait.

use super::support::QueuedSession;
use super::support::finishing;
use super::support::sent;
use super::support::waiting;
use jade_protocol::HostSessions;
use jade_protocol::PromptQueue;
use jade_protocol::SessionState;
use jade_protocol::error_code;
use serde_json::json;

#[tokio::test]
async fn a_session_that_settles_during_a_turn_runs_its_queue_first() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	queue.call_ok("session/settle", json!({})).await;
	queue.finish().await;
	queue.until_asked().await;

	let details = queue.snapshot().await.details;

	assert_eq!((details.state, details.settles_after_turn), (SessionState::Working, true));

	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;

	assert_eq!((snapshot.details.state, snapshot.details.settles_after_turn), (SessionState::Settled, false));
	assert_eq!(queue.prompts_of_agents(), ["first", "A"]);
}

#[tokio::test]
async fn a_settled_session_keeps_its_paused_queue_until_it_comes_back() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	queue.call_ok("session/settle", json!({})).await;
	queue.call_ok("session/cancel", json!({})).await;
	queue.until_rest().await;

	let settled = queue.snapshot().await;

	assert_eq!(settled.details.state, SessionState::Settled);
	assert_eq!(waiting(&settled.queue), ["A"]);

	queue.call_ok("session/bring_back", json!({})).await;

	let back = queue.snapshot().await;

	assert_eq!(back.details.state, SessionState::Active);
	assert_eq!(back.queue, settled.queue);
	assert_eq!(queue.prompts_of_agents(), ["first"]);
}

#[tokio::test]
async fn no_prompt_of_a_deleted_session_runs() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	queue.call_ok("session/delete", json!({})).await;
	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;

	assert_eq!(snapshot.details.state, SessionState::Settled);
	assert_eq!(snapshot.queue, PromptQueue::default());
	assert_eq!((sent(&snapshot), queue.prompts_of_agents()), (vec!["first".to_owned()], vec!["first".to_owned()]));
}

#[tokio::test]
async fn a_paused_queue_lets_the_host_stop_and_does_not_go_on_after_that() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	assert!(queue.fixture.sessions.close_when_idle().is_err(), "a turn runs");

	queue.call_ok("session/cancel", json!({})).await;
	queue.until_rest().await;

	assert_eq!(queue.fixture.sessions.work(), HostSessions::default());
	assert_eq!(queue.fixture.sessions.close_when_idle(), Ok(()));

	for (method, parameters) in [("queue/continue", json!({})), ("queue/send_now", json!({ "message": messages[0] }))] {
		let error = queue.call(method, parameters).await.expect_err("the host stops");

		assert_eq!(error.code, error_code::HOST_STOPPING, "{method}");
	}

	assert_eq!(queue.prompts_of_agents(), ["first"]);
}

/// Asks the host to stop all the time while the agent works through the queue.
/// There is no moment between two turns at which the host agrees.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_host_does_not_stop_between_two_prompts_of_a_queue() {
	let mut script = finishing();
	script["prompt"] =
		json!([{ "keep": "kept.jsonl" }, { "sleep": 20 }, crate::agent::tests::script::done("turnEnded")]);

	let mut queue = QueuedSession::new(&script).await;
	let prompts: Vec<String> = (0..10).map(|number| return number.to_string()).collect();

	for prompt in &prompts {
		queue.prompt(prompt).await;
	}

	let sessions = queue.fixture.sessions.clone();

	let stopped = tokio::spawn(async move {
		while sessions.close_when_idle().is_err() {
			tokio::task::yield_now().await;
		}
	});

	crate::test_support::within(stopped).await.expect("the host agrees in the end");

	assert_eq!(queue.prompts_of_agents(), prompts, "every prompt ran before the host agreed");
	assert_eq!(queue.snapshot().await.queue, PromptQueue::default());
}
