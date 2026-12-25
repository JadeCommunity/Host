//! What a person changes in a queue, also from two clients at the same time.

use super::support::QueuedSession;
use super::support::finishing;
use super::support::sent;
use super::support::text;
use super::support::text_of;
use super::support::waiting;
use crate::agent::tests::script::ends_turn;
use crate::agent::tests::support::Client;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptQueue;
use jade_protocol::SessionIdentifier;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// Reads updates of the session until its queue is `expected`.
async fn until_queue(client: &mut Client, mut queue: PromptQueue, expected: &[&str]) {
	while waiting(&queue) != expected {
		queue.apply(&client.next_update().await);
	}
}

#[tokio::test]
async fn a_removed_prompt_never_reaches_the_agent_and_leaves_every_client() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;
	let mut other = queue.fixture.client().await;

	other.subscribe_from(&format!("session/{}", queue.session), None).await;

	let Update::SessionSnapshot(snapshot) = other.next_update().await else {
		panic!("a new client starts with a snapshot");
	};

	queue.call_ok("queue/remove", json!({ "message": messages[0] })).await;
	until_queue(&mut other, snapshot.queue, &["B"]).await;

	queue.finish().await;
	queue.until_asked().await;
	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "B"]);
	assert_eq!(sent(&queue.snapshot().await), ["first", "B"]);
}

#[tokio::test]
async fn an_edited_prompt_keeps_its_place_and_the_agent_gets_the_new_text() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	queue
		.call_ok("queue/edit", json!({ "message": messages[0], "content": text("changed") }))
		.await;

	queue.finish().await;

	let updates = queue.until_asked().await;

	let edited: Vec<_> = updates
		.iter()
		.filter_map(|update| {
			return match update {
				Update::SessionQueuedPrompt(prompt) => Some((&prompt.message, text_of(&prompt.content))),
				_ => None,
			};
		})
		.collect();

	assert_eq!(edited.last(), Some(&(&messages[0], "changed".to_owned())));
	assert_eq!(queue.prompts_of_agents(), ["first", "changed"]);
	assert_eq!(waiting(&queue.queue), ["B"]);
}

#[tokio::test]
async fn a_prompt_moves_before_another_one_or_to_the_end() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B", "C"]).await;
	let [a, b, c] = messages.as_slice() else {
		panic!("three prompts wait");
	};

	let moves = [
		(json!({ "message": c, "before": a }), ["C", "A", "B"]),
		(json!({ "message": c, "before": b }), ["A", "C", "B"]),
		(json!({ "message": a }), ["C", "B", "A"]),
		(json!({ "message": b, "before": b }), ["C", "B", "A"]),
		(json!({ "message": a }), ["C", "B", "A"]),
	];

	for (parameters, expected) in moves {
		queue.call_ok("queue/move", parameters.clone()).await;

		assert_eq!(waiting(&queue.snapshot().await.queue), expected, "{parameters}");
	}
}

#[tokio::test]
async fn a_change_of_a_prompt_that_left_the_queue_names_the_prompt() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;
	let [taken, left] = messages.as_slice() else {
		panic!("two prompts wait");
	};

	queue.finish().await;
	queue.until_asked().await;

	let changes = [
		("queue/remove", json!({ "message": taken })),
		("queue/edit", json!({ "message": taken, "content": text("late") })),
		("queue/move", json!({ "message": taken })),
		("queue/move", json!({ "message": left, "before": taken })),
		("queue/send_now", json!({ "message": taken })),
	];

	for (method, parameters) in changes {
		let error = queue.call(method, parameters).await.expect_err("the prompt runs");

		assert_eq!(error.code, error_code::QUEUED_PROMPT_NOT_FOUND, "{method}");
		assert_eq!(
			error.data,
			Some(json!({ "reason": "queuedPromptNotFound", "session": queue.session, "message": taken }))
		);
	}

	let snapshot = queue.snapshot().await;

	assert_eq!(sent(&snapshot), ["first", "A"], "a client finds the message in the transcript");
	assert_eq!(waiting(&snapshot.queue), ["B"]);
	assert!(snapshot.turn.stop_reason.is_none(), "the refused request did not cancel the turn");
}

#[tokio::test]
async fn a_change_of_an_unknown_session_fails() {
	let mut queue = QueuedSession::new(&finishing()).await;
	queue.session = SessionIdentifier::new("nothing");

	let message = json!({ "message": "message" });

	let changes = [
		("queue/remove", message.clone()),
		("queue/edit", json!({ "message": "message", "content": [] })),
		("queue/move", message.clone()),
		("queue/send_now", message),
		("queue/continue", json!({})),
	];

	for (method, parameters) in changes {
		let error = queue.call(method, parameters).await.expect_err("there is no session");

		assert_eq!(error.code, error_code::SESSION_NOT_FOUND, "{method}");
	}
}

/// Every change that a client asks for while another one and the agent change the
/// queue too. A change of a prompt that left fails, and nothing else does.
async fn change(client: &mut Client, session: &SessionIdentifier, messages: &[MessageIdentifier], turn: usize) {
	let message = &messages[turn % messages.len()];
	let before = &messages[(turn * 7 + 3) % messages.len()];

	let (method, parameters) = match turn % 5 {
		0 => ("queue/remove", json!({ "session": session, "message": message })),
		1 | 2 => ("queue/move", json!({ "session": session, "message": message, "before": before })),
		3 => {
			("queue/edit", json!({ "session": session, "message": message, "content": text(&format!("edit {turn}")) }))
		}
		_ => ("session/prompt", json!({ "session": session, "prompt": text(&format!("late {turn}")) })),
	};

	let result: Result<Value, _> = client.call(method, &parameters).await;

	if let Err(error) = result {
		assert_eq!(error.code, error_code::QUEUED_PROMPT_NOT_FOUND, "{method}: {error:?}");
	}
}

/// Two clients change the queue while the agent works through it. Both end with
/// the queue that the host has, and every prompt ran once at most.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_clients_that_change_the_queue_at_once_see_the_same_in_the_end() {
	let (mut queue, messages) = QueuedSession::with_prompts(&finishing(), &["A", "B", "C", "D", "E", "F"]).await;
	let mut clients = Vec::new();

	for offset in 0..2 {
		let mut client = queue.fixture.client().await;
		let session = queue.session.clone();
		let messages = messages.clone();

		clients.push(tokio::spawn(async move {
			client.subscribe(&session).await;

			for turn in 0..15 {
				change(&mut client, &session, &messages, turn * 2 + offset).await;
			}

			return client;
		}));
	}

	for _ in 0..3 {
		queue.finish().await;
		queue.until_asked().await;
	}

	let mut views = Vec::new();

	for client in clients {
		views.push((client.await.expect("the client changes the queue"), PromptQueue::default()));
	}

	let snapshot = queue.snapshot().await;

	queue.call_ok("session/cancel", json!({})).await;

	for (client, view) in &mut views {
		let mut before_the_cancel = PromptQueue::default();

		// The turn that the cancel ends is the only one that ends so.
		for update in client
			.updates_until(|update| {
				return ends_turn(update)
					&& matches!(update, Update::SessionTurn(turn)
						if turn.stop_reason == Some(jade_protocol::StopReason::Cancelled));
			})
			.await
		{
			before_the_cancel.apply(&update);
		}

		*view = before_the_cancel;
	}

	for (_, view) in &views {
		assert_eq!(*view, snapshot.queue);
	}

	let mut ran = queue.prompts_of_agents();

	assert_eq!(sent(&snapshot), ran, "the agent got what the transcript has, in that order");

	let count = ran.len();
	ran.sort();
	ran.dedup();

	assert_eq!(ran.len(), count, "no prompt ran twice");
}
