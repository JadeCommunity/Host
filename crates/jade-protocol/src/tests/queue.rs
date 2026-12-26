//! The queue of a session, as the updates change it (T-0021).

use super::TestResult;
use super::samples;
use crate::ContentBlock;
use crate::MessageIdentifier;
use crate::MessageRole;
use crate::MessageSender;
use crate::MessageUpdate;
use crate::PromptQueue;
use crate::QueuePause;
use crate::QueueUpdate;
use crate::QueuedPromptUpdate;
use crate::SenderPurpose;
use crate::SessionIdentifier;
use crate::SessionPromptResult;
use crate::SessionSnapshot;
use crate::TextContent;
use crate::Update;
use serde_json::json;

fn text(text: &str) -> Vec<ContentBlock> {
	return vec![ContentBlock::Text(TextContent::new(text))];
}

fn queued(message: &str, content: &str) -> Update {
	return Update::SessionQueuedPrompt(QueuedPromptUpdate {
		session: samples::session_identifier(),
		message: MessageIdentifier::new(message),
		content: text(content),
		senders: Vec::new(),
	});
}

fn arranged(prompts: &[&str], paused: Option<QueuePause>) -> Update {
	let prompts = prompts.iter().copied().map(MessageIdentifier::new).collect();

	return Update::SessionQueue(QueueUpdate {
		session: samples::session_identifier(),
		prompts,
		reports: Vec::new(),
		paused,
		wakes: None,
	});
}

/// The reports of the sessions `reports` wait, and nothing else.
fn reporting(reports: &[&str], paused: Option<QueuePause>) -> Update {
	return Update::SessionQueue(QueueUpdate {
		session: samples::session_identifier(),
		prompts: Vec::new(),
		reports: reports.iter().copied().map(SessionIdentifier::new).collect(),
		paused,
		wakes: None,
	});
}

fn message(message: &str) -> Update {
	return message_from(message, &[]);
}

/// A message with a block of each of `senders`.
fn message_from(message: &str, senders: &[(&str, SenderPurpose)]) -> Update {
	let senders = senders
		.iter()
		.map(|(session, purpose)| {
			return MessageSender::new(SessionIdentifier::new(*session), purpose.clone());
		})
		.collect();

	return Update::SessionMessage(MessageUpdate {
		session: samples::session_identifier(),
		message: MessageIdentifier::new(message),
		role: MessageRole::User,
		content: Some(text("first")),
		senders,
	});
}

/// A queue with the prompts `a`, `b` and `c`.
fn queue_of_three() -> PromptQueue {
	let mut queue = PromptQueue::default();

	for name in ["a", "b", "c"] {
		assert!(queue.apply(&queued(name, name)));
	}

	return queue;
}

fn order(queue: &PromptQueue) -> Vec<&str> {
	return queue.prompts.iter().map(|prompt| return prompt.message.as_str()).collect();
}

#[test]
fn a_prompt_joins_the_end_and_a_change_of_its_content_keeps_its_place() {
	let mut queue = queue_of_three();

	assert!(queue.apply(&queued("b", "changed")));
	assert_eq!(order(&queue), ["a", "b", "c"]);
	assert_eq!(queue.prompts[1].content, text("changed"));
	assert!(!queue.apply(&queued("b", "changed")), "the same content changes nothing");
}

#[test]
fn a_message_takes_its_prompt_out_of_the_queue() {
	let mut queue = queue_of_three();

	assert!(queue.apply(&message("b")));
	assert_eq!(order(&queue), ["a", "c"]);
	assert!(!queue.apply(&message("b")), "another update of the message changes nothing");
}

#[test]
fn the_order_leaves_out_what_was_removed_and_what_the_queue_does_not_have() {
	let mut queue = queue_of_three();

	assert!(queue.apply(&arranged(&["c", "unknown", "a"], None)));
	assert_eq!(order(&queue), ["c", "a"]);
	assert!(!queue.apply(&arranged(&["c", "a"], None)), "the same order changes nothing");
}

#[test]
fn a_queue_stays_paused_until_it_goes_on_or_is_empty() {
	let mut queue = queue_of_three();
	let pause = Some(QueuePause::TurnNotFinished);

	assert!(queue.apply(&arranged(&["a", "b", "c"], pause.clone())));
	assert!(queue.apply(&message("a")));
	assert_eq!(queue.paused, pause);

	let mut other = queue.clone();
	assert!(other.apply(&arranged(&["b", "c"], None)));
	assert_eq!(other.paused, None);

	queue.apply(&message("b"));
	queue.apply(&message("c"));
	assert_eq!(queue, PromptQueue::default());
}

#[test]
fn a_message_takes_the_reports_out_that_it_has() {
	let mut queue = PromptQueue::default();
	let pause = Some(QueuePause::TurnNotFinished);

	assert!(queue.apply(&reporting(&["one", "two", "three"], pause.clone())));

	let some = [("one", SenderPurpose::Report), ("two", SenderPurpose::Message), ("three", SenderPurpose::Report)];

	assert!(queue.apply(&message_from("reports", &some)));
	assert_eq!(queue.reports, [SessionIdentifier::new("two")], "a message of a session is no report");
	assert_eq!(queue.paused, pause);

	assert!(queue.apply(&message_from("last", &[("two", SenderPurpose::Report)])));
	assert_eq!(queue, PromptQueue::default());
}

/// A person stopped a session while those that it started work. Their reports
/// will wait, although none does yet.
#[test]
fn a_queue_without_anything_in_it_is_paused_when_the_host_says_so() -> TestResult {
	let mut queue = PromptQueue::default();

	assert!(queue.apply(&reporting(&[], Some(QueuePause::TurnNotFinished))));
	assert!(!queue.apply(&message("reply")), "a message of something else changes nothing");
	assert_eq!(queue.paused, Some(QueuePause::TurnNotFinished));

	let snapshot = SessionSnapshot { queue, ..samples::session_snapshot() };
	let written = serde_json::to_value(&snapshot)?;

	assert_eq!(serde_json::from_value::<SessionSnapshot>(written)?, snapshot);

	return Ok(());
}

/// A client and a host from before the queue write neither member, and get
/// neither when nothing waits.
#[test]
fn a_session_without_a_queue_is_written_as_it_was_before_there_was_one() -> TestResult {
	let result = json!({ "message": "message-0" });
	let decoded: SessionPromptResult = serde_json::from_value(result.clone())?;

	assert!(!decoded.queued);
	assert_eq!(serde_json::to_value(decoded)?, result);

	let snapshot = SessionSnapshot { queue: PromptQueue::default(), ..samples::session_snapshot() };
	let written = serde_json::to_value(&snapshot)?;

	assert_eq!(written.get("queue"), None);
	assert_eq!(serde_json::from_value::<SessionSnapshot>(written)?, snapshot);

	return Ok(());
}
