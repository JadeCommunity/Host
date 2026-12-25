//! The order in which the prompts run.

use super::support::QueuedSession;
use super::support::finishing;
use super::support::sent;
use super::support::waiting;
use crate::agent::tests::script::turns;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::json;

#[tokio::test]
async fn two_prompts_during_a_turn_wait_and_run_in_their_order() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	assert_eq!(waiting(&queue.snapshot().await.queue), ["A", "B"]);
	assert_eq!(queue.prompts_of_agents(), ["first"]);

	for (count, message) in messages.iter().enumerate() {
		queue.finish().await;
		queue.until_asked().await;

		let snapshot = queue.snapshot().await;
		let started = snapshot.turn_times.last().map(|times| return &times.prompt);

		assert_eq!(started, Some(message), "the message has the identifier that the prompt had in the queue");
		assert_eq!(queue.queue.prompts.len(), messages.len() - 1 - count);
	}

	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "A", "B"]);
	assert_eq!(sent(&snapshot), ["first", "A", "B"]);
	assert_eq!(snapshot.queue, PromptQueue::default());
	assert_eq!(snapshot.turn_times.len(), 3);
}

/// A client that tells the person when a session is done does so once, after the
/// last prompt.
#[tokio::test]
async fn a_session_works_from_the_first_prompt_to_the_last() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;
	let mut index = queue.fixture.client().await;

	index.subscribe_from(INDEX_TOPIC, None).await;
	index.next_update().await;

	for _ in 0..2 {
		queue.finish().await;
		queue.until_asked().await;
	}

	queue.finish().await;
	queue.until_rest().await;

	loop {
		let update = index.next_numbered().await;

		let Update::IndexSession(session) = update.payload else {
			panic!("the index tells sessions");
		};

		if session.state != SessionState::Working {
			assert_eq!(update.sequence, queue.fixture.sessions.index_topic().latest_sequence());

			return;
		}
	}
}

#[tokio::test]
async fn a_prompt_to_an_idle_session_goes_at_once_and_the_queue_stays_empty() {
	let mut queue = QueuedSession::new(&finishing()).await;
	let result = queue.prompt("first").await;
	let updates = queue.until_asked().await;

	assert!(!result.queued);
	assert_eq!(queue.prompts_of_agents(), ["first"]);
	assert!(updates.iter().all(|update| {
		return !matches!(update, Update::SessionQueue(_) | Update::SessionQueuedPrompt(_));
	}));
}

#[tokio::test]
async fn a_prompt_sent_now_cancels_the_turn_goes_first_and_the_others_follow() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B", "C"]).await;

	queue.call_ok("queue/send_now", json!({ "message": messages[1] })).await;

	let updates = queue.until_asked().await;

	assert!(turns(&updates).contains(&(TurnState::Idle, Some(StopReason::Cancelled))));
	assert_eq!(queue.prompts_of_agents(), ["first", "B"]);
	assert_eq!((waiting(&queue.queue), &queue.queue.paused), (vec!["A".to_owned(), "C".to_owned()], &None));

	// The cancel did not pause the queue.
	queue.finish().await;
	queue.until_asked().await;
	queue.finish().await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "B", "A", "C"]);
}

#[tokio::test]
async fn a_prompt_sent_now_goes_without_a_turn_and_the_others_stay_paused() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	queue.call_ok("session/cancel", json!({})).await;
	queue.until_rest().await;
	queue.call_ok("queue/send_now", json!({ "message": messages[1] })).await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "B"]);

	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "B"]);
	assert_eq!(waiting(&queue.queue), ["A"]);
	assert_eq!(queue.queue.paused, Some(QueuePause::TurnNotFinished));
}

#[tokio::test]
async fn a_cancel_after_send_now_keeps_the_prompt_first_in_a_paused_queue() {
	// The agent does not end its turn for the first cancel.
	let mut script = finishing();
	script["cancel"] = json!([]);
	script["answer"] = json!([crate::agent::tests::script::done("cancelled")]);

	let (mut queue, messages) = QueuedSession::with_prompts(&script, &["A", "B"]).await;

	queue.call_ok("queue/send_now", json!({ "message": messages[1] })).await;
	queue.call_ok("session/cancel", json!({})).await;
	queue.call_ok("session/close", json!({})).await;
	queue.until_rest().await;

	assert_eq!(queue.prompts_of_agents(), ["first"]);
	assert_eq!(waiting(&queue.queue), ["B", "A"]);
	assert_eq!(queue.queue.paused, Some(QueuePause::TurnNotFinished));
}

#[tokio::test]
async fn a_queue_with_as_many_prompts_as_it_takes_refuses_another() {
	let prompts: Vec<String> = (0..jade_protocol::MAXIMUM_QUEUED_PROMPTS)
		.map(|number| return number.to_string())
		.collect();

	let prompts: Vec<&str> = prompts.iter().map(String::as_str).collect();
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &prompts).await;
	let error = queue
		.send(&super::support::text("too many"))
		.await
		.expect_err("the queue is full");

	assert_eq!(error.code, error_code::QUEUE_FULL);
	assert_eq!(error.data, Some(json!({ "reason": "queueFull", "session": queue.session, "maximum": prompts.len() })));

	queue.call_ok("queue/remove", json!({ "message": messages[0] })).await;

	assert!(queue.prompt("one more").await.queued);
}
