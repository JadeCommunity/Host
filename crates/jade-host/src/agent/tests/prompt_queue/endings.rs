//! What a queue does after each way in which a turn ends.

use super::support::QueuedSession;
use super::support::finishing;
use super::support::script;
use super::support::waiting;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::test_support::within;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use serde_json::Value;
use serde_json::json;

/// Runs a turn that ends as `ending` says while two prompts wait, checks that
/// the queue pauses, and continues it.
async fn assert_pauses(ending: &Value, reason: Option<StopReason>, ends_agent: bool) {
	let (mut queue, _) = QueuedSession::with_prompts(&script(ending), &["A", "B"]).await;

	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;

	assert_eq!(snapshot.turn.stop_reason, reason);
	assert_eq!(snapshot.details.state, SessionState::Active);
	assert_eq!(waiting(&snapshot.queue), ["A", "B"], "{reason:?}");
	assert_eq!(snapshot.queue.paused, Some(QueuePause::TurnNotFinished), "{reason:?}");
	assert!(snapshot.details.queue_paused, "the index says it too");
	assert_eq!(queue.queue, snapshot.queue, "the updates give what the snapshot has");
	assert_eq!(queue.prompts_of_agents(), ["first"]);

	// It returns once the process ended of an agent that already ends, and another agent can start.
	if ends_agent {
		queue.call_ok("session/close", json!({})).await;
	}

	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "A"], "{reason:?}");
	assert_eq!((waiting(&queue.queue), &queue.queue.paused), (vec!["B".to_owned()], &None));
	assert!(!queue.snapshot().await.details.queue_paused);
}

#[tokio::test]
async fn a_turn_that_did_not_finish_pauses_the_queue_until_a_person_continues_it() {
	let later = StopReason::Unknown("addedLater".to_owned());

	assert_pauses(&done("cancelled"), Some(StopReason::Cancelled), false).await;
	assert_pauses(&done("refused"), Some(StopReason::Refused), false).await;
	assert_pauses(&done("limitReached"), Some(StopReason::LimitReached), false).await;
	assert_pauses(&done("addedLater"), Some(later), false).await;

	// Claude Code gives no reason for a turn that failed.
	assert_pauses(&print(&json!({ "type": "done" })), None, false).await;
}

#[tokio::test]
async fn a_sign_in_pauses_the_queue() {
	let ending = print(&json!({ "type": "signIn", "hint": "Sign in with `scripted login`." }));

	assert_pauses(&ending, Some(StopReason::Refused), true).await;
}

#[tokio::test]
async fn an_agent_that_exits_pauses_the_queue_and_continuing_starts_another() {
	assert_pauses(&json!({ "exit": 3 }), Some(StopReason::AgentExited), true).await;
}

#[tokio::test]
async fn an_agent_that_exits_after_a_finished_turn_leaves_no_prompt_behind() {
	let mut script = finishing();
	script["answer"] = json!([done("turnEnded"), { "exit": 0 }]);

	let (mut queue, _) = QueuedSession::with_prompts(&script, &["A", "B"]).await;

	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;

	// The host may see the end of the process before or after it gives the agent the next prompt.
	let kept = [super::support::sent(&snapshot), waiting(&snapshot.queue)].concat();

	assert_eq!(kept, ["first", "A", "B"]);
	assert_eq!(snapshot.queue.paused, Some(QueuePause::TurnNotFinished));
}

#[tokio::test]
async fn a_cancel_pauses_the_queue_and_the_next_prompt_goes_at_once() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	queue.call_ok("session/cancel", json!({})).await;
	queue.until_rest().await;

	assert_eq!(queue.queue.paused, Some(QueuePause::TurnNotFinished));

	let correction = queue.prompt("Do that instead").await;
	queue.until_asked().await;

	assert!(!correction.queued);
	assert_eq!(queue.prompts_of_agents(), ["first", "Do that instead"]);
	assert!(queue.prompt("B").await.queued);

	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(waiting(&queue.queue), ["A", "B"], "the queue is still paused after the turn finished");
	assert_eq!(queue.queue.paused, Some(QueuePause::TurnNotFinished));
	assert_eq!(queue.prompts_of_agents().len(), 2);
}

#[tokio::test]
async fn a_queue_that_continues_during_a_turn_goes_on_when_the_turn_finished() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	queue.call_ok("session/cancel", json!({})).await;
	queue.until_rest().await;
	queue.prompt("second").await;
	queue.until_asked().await;

	// A second client that asks the same changes nothing.
	queue.call_ok("queue/continue", json!({})).await;
	queue.call_ok("queue/continue", json!({})).await;

	assert_eq!(queue.prompts_of_agents(), ["first", "second"]);
	assert_eq!(queue.snapshot().await.turn.state, TurnState::WaitingForAnswer);

	queue.finish().await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "second", "A"]);
	assert_eq!(queue.queue, PromptQueue::default());
}

#[tokio::test]
async fn continuing_an_empty_queue_starts_no_agent() {
	let mut queue = QueuedSession::new(&finishing()).await;

	queue.call_ok("session/close", json!({})).await;
	queue.call_ok("queue/continue", json!({})).await;

	assert!(!queue.fixture.sessions.has_agent(&queue.session));
}

#[tokio::test]
async fn a_queue_stays_paused_when_its_agent_cannot_start() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A"]).await;

	queue.call_ok("session/close", json!({})).await;
	queue.until_rest().await;
	std::fs::rename(queue.fixture.folder("first"), queue.fixture.folder("moved")).expect("the folder moves");

	for (method, parameters) in [("queue/continue", json!({})), ("queue/send_now", json!({ "message": messages[0] }))] {
		let error = queue.call(method, parameters).await.expect_err("the folder is gone");

		assert_eq!(error.code, jade_protocol::error_code::PROJECT_FOLDER_MISSING);
	}

	let snapshot = queue.snapshot().await;

	assert_eq!((waiting(&snapshot.queue), snapshot.queue.paused.is_some()), (vec!["A".to_owned()], true));
}

#[tokio::test]
async fn a_queue_waits_over_a_restart_of_the_host_until_a_person_continues_it() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	within(queue.fixture.restart()).await;

	let snapshot = queue.follow_again().await;

	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert_eq!(waiting(&snapshot.queue), ["A", "B"]);
	assert_eq!(snapshot.queue.paused, Some(QueuePause::HostStopped));
	assert!(!queue.fixture.sessions.has_agent(&queue.session));
	assert_eq!(queue.prompts_of_agents(), ["first"]);

	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;
	queue.finish().await;
	queue.until_asked().await;
	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "A", "B"]);
	assert_eq!(queue.snapshot().await.queue, PromptQueue::default());
}
