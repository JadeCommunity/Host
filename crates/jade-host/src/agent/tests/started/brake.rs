//! Sessions that wake each other without the person.

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use jade_protocol::QueuePause;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use serde_json::json;

/// How many wakes in a row the tests let.
const WAKES: u64 = 3;

/// A session of the person at rest, and one that it started, which works.
async fn host() -> (ToolHost, SessionIdentifier, SessionIdentifier) {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.fixture.set_wakes_in_a_row(WAKES);

	let started = host.start("Task").await;
	host.until_ready(&started).await;

	return (host, parent, started);
}

/// The agent of `from` writes to the parent, whose agent answers with a turn.
async fn wake(host: &mut ToolHost, from: &SessionIdentifier) {
	let parent = host.parent.clone();

	host.tool(from, "message", json!({ "text": "And now?" }))
		.await
		.expect("the parent gets it");
	host.finish(&parent).await;
	host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
		.await;
}

async fn pause_of(host: &ToolHost, session: &SessionIdentifier) -> (Option<QueuePause>, Option<u64>) {
	let queue = host.snapshot(session).await.queue;

	return (queue.paused, queue.wakes);
}

#[tokio::test]
async fn an_agent_that_others_wake_again_and_again_waits_for_the_person() {
	let (mut host, parent, started) = host().await;

	for _ in 0..WAKES {
		wake(&mut host, &started).await;
	}

	assert_eq!(pause_of(&host, &parent).await, (None, None), "nothing waits yet");

	let waits = host
		.tool(&started, "message", json!({ "text": "And now?" }))
		.await
		.expect("the message is taken");

	assert_eq!(waits, json!({ "queued": true }));
	assert_eq!(pause_of(&host, &parent).await, (Some(QueuePause::WokenTooOften), Some(WAKES)));

	let details = host.details(&parent);

	assert_eq!((details.state, details.queue_paused, details.woken_too_often), (SessionState::Active, true, true));

	// The person talks to another session, and that says nothing about this one.
	host.prompt(&started, "How is it going?").await;
	host.finish(&started).await;

	assert_eq!(pause_of(&host, &parent).await.0, Some(QueuePause::WokenTooOften));

	host.call("queue/continue", &parent).await;
	host.finish(&parent).await;

	let details = host.details(&parent);

	assert_eq!((details.queue_paused, details.woken_too_often), (false, false));

	host.wait_until("the report", |host| return host.reports().len() == 1).await;
	host.finish(&parent).await;
	host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
		.await;
	host.prompt(&started, "Once more").await;
	wake(&mut host, &started).await;

	assert_eq!(pause_of(&host, &parent).await, (None, None), "the count went from zero");
}

#[tokio::test]
async fn a_report_waits_for_the_person_too() {
	let (mut host, parent, started) = host().await;

	for _ in 0..WAKES {
		wake(&mut host, &started).await;
	}

	host.finish(&started).await;
	host.wait_until("the pause", |host| return host.details(&parent).woken_too_often)
		.await;

	assert_eq!(host.snapshot(&parent).await.queue.reports, [started]);
	assert_eq!(host.reports(), Vec::<String>::new());

	host.prompt(&parent, "What is new?").await;

	assert!(!host.details(&parent).woken_too_often, "the person is back");

	host.finish(&parent).await;
	host.until_reported(1).await;
}

/// The parent wakes the started session, which has a count of its own. A message of
/// the parent goes past any other pause.
#[tokio::test]
async fn a_parent_cannot_wake_a_session_without_an_end_either() {
	let (mut host, parent, started) = host().await;

	host.prompt(&parent, "Lead").await;
	host.finish(&started).await;

	for _ in 0..WAKES {
		assert!(!host.message(&started, "Again").await);

		host.finish(&started).await;
		host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
			.await;
	}

	assert!(host.message(&started, "Again").await, "it waits");
	assert_eq!(pause_of(&host, &started).await, (Some(QueuePause::WokenTooOften), Some(WAKES)));
	assert!(!host.details(&parent).woken_too_often);
}

/// A word of the person counts from zero, also in the middle.
#[tokio::test]
async fn a_word_of_the_person_starts_the_count_again() {
	let (mut host, parent, started) = host().await;

	for round in 0..3 {
		for _ in 1..WAKES {
			wake(&mut host, &started).await;
		}

		host.prompt(&parent, "Good").await;
		host.finish(&parent).await;
		host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
			.await;

		assert_eq!(pause_of(&host, &parent).await, (None, None), "round {round}");
	}
}

/// The agent asks the person something each time that another session wakes it, so
/// the person follows what it does.
#[tokio::test]
async fn an_answer_of_the_person_is_a_word_too() {
	let mut host = ToolHost::new(&json!({
		"start": [
			print(&json!({ "type": "session", "identifier": "agent-1" })),
			print(&json!({ "type": "options", "model": "small" })),
		],
		"prompt": [print(&json!({ "type": "question" }))],
		"answer": [done("turnEnded")],
	}))
	.await;

	let parent = host.parent.clone();

	host.fixture.set_wakes_in_a_row(WAKES);

	let started = host.start("Task").await;
	host.until_ready(&started).await;

	for wake in 0..=WAKES {
		let sent = host
			.tool(&started, "message", json!({ "text": "And now?" }))
			.await
			.expect("the parent gets it");

		assert_eq!(sent, json!({ "queued": false }), "wake {wake}");

		host.wait_until("the question", |host| return host.details(&parent).waiting_for_person)
			.await;

		let answer = json!({ "type": "choice", "options": ["yes"] });

		host.client
			.call("question/answer", &json!({ "session": parent, "question": "question", "answer": answer }))
			.await
			.expect("the answer is taken");

		host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
			.await;
	}
}

/// One that waits for the person goes on under the session, so its parent does not
/// take it for finished, and the person can settle all of it.
#[tokio::test]
async fn a_paused_session_has_not_finished_and_can_settle() {
	let (mut host, parent, middle) = host().await;
	let bottom = host.start_under(&middle, "Bottom").await;

	host.until_ready(&bottom).await;
	host.finish(&middle).await;

	for _ in 0..WAKES {
		host.wait_until("the rest", |host| return host.details(&middle).state == SessionState::Active)
			.await;
		host.tool(&bottom, "message", json!({ "text": "And now?" }))
			.await
			.expect("the middle one gets it");
		host.finish(&middle).await;
	}

	host.finish(&bottom).await;
	host.wait_until("the pause", |host| return host.details(&middle).woken_too_often)
		.await;

	assert_eq!(host.snapshot(&parent).await.queue.reports, [], "the person decides whether it goes on");

	host.call("session/settle", &parent).await;

	for session in [&parent, &middle, &bottom] {
		assert_eq!(host.details(session).state, SessionState::Settled);
	}
}

/// The brake holds a session while a message of its parent waits there. The parent
/// has not finished before the person decides, and then all of it reaches the top.
#[tokio::test]
async fn a_message_that_the_brake_holds_is_still_to_come() {
	let (mut host, top, middle) = host().await;

	host.prompt(&top, "Lead").await;

	let bottom = host.start_under(&middle, "Bottom").await;
	host.until_ready(&bottom).await;
	host.finish(&bottom).await;

	for _ in 0..WAKES {
		host.until_rest(&bottom).await;
		host.tool(&middle, "message", json!({ "session": bottom, "text": "More" }))
			.await
			.expect("the bottom one gets it");
		host.finish(&bottom).await;
	}

	host.until_rest(&bottom).await;
	host.tool(&middle, "message", json!({ "session": bottom, "text": "The last part" }))
		.await
		.expect("it waits");

	assert!(host.details(&bottom).woken_too_often);

	host.finish(&middle).await;
	host.until_reports_of("Bottom", 1).await;
	host.finish(&middle).await;
	host.until_rest(&middle).await;

	assert_eq!(host.snapshot(&top).await.queue.reports, [], "the last part is to come");

	host.call("queue/continue", &bottom).await;
	host.finish(&bottom).await;
	host.until_reports_of("Bottom", 2).await;
	host.finish(&middle).await;
	host.finish(&top).await;
	host.until_report_of("Task").await;
}

/// The parent stops the session before each message, so that it is paused. It goes
/// past that pause, and not past the count.
#[tokio::test]
async fn a_parent_that_stops_a_session_first_does_not_get_past_the_brake() {
	let (mut host, top, middle) = host().await;
	let bottom = host.start_under(&middle, "Bottom").await;

	host.until_ready(&bottom).await;
	host.finish(&middle).await;

	for wake in 0..WAKES {
		host.until_rest(&middle).await;

		assert!(!host.message(&middle, "Again").await, "wake {wake}");

		host.tool(&top, "stop", json!({ "session": middle })).await.expect("it stops");
	}

	host.until_rest(&middle).await;

	assert!(host.message(&middle, "Again").await, "it waits");
	assert_eq!(pause_of(&host, &middle).await, (Some(QueuePause::WokenTooOften), Some(WAKES)));
}

/// The person settles a session that the brake holds. Its report does not say that a
/// message lets it go on, because none does.
#[tokio::test]
async fn the_report_of_a_session_that_the_brake_holds_says_who_lets_it_go_on() {
	let (mut host, _, middle) = host().await;
	let bottom = host.start_under(&middle, "Bottom").await;

	host.until_ready(&bottom).await;
	host.finish(&middle).await;

	for _ in 0..WAKES {
		host.until_rest(&middle).await;
		host.tool(&bottom, "message", json!({ "text": "And now?" }))
			.await
			.expect("the middle one gets it");
		host.finish(&middle).await;
	}

	host.finish(&bottom).await;
	host.wait_until("the pause", |host| return host.details(&middle).woken_too_often)
		.await;
	host.call("session/settle", &middle).await;

	let report = host.until_reports_of("Task", 1).await.remove(0);

	assert!(report.contains(" so only the person lets it go on."), "{report}");
	assert!(!report.contains("a message from you"), "{report}");
}
