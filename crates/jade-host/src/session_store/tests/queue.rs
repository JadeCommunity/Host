//! The store keeps the prompts that wait in the queue of a session (T-0021).

use super::support::TestHost;
use super::support::TestSession;
use super::support::message;
use super::support::messages;
use super::support::snapshot_of;
use crate::session_store::SessionStore;
use crate::socket::DEFAULT_RETENTION;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageSender;
use jade_protocol::MessageUpdate;
use jade_protocol::QueuePause;
use jade_protocol::QueueUpdate;
use jade_protocol::QueuedPromptUpdate;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::TextContent;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use rusqlite::Connection;
use std::sync::Arc;

const SESSION: &str = "queued";

/// The prompt `name` joins the queue, or its text changes.
fn prompt(name: &str, text: &str) -> Update {
	return Update::SessionQueuedPrompt(QueuedPromptUpdate {
		session: SessionIdentifier::new(SESSION),
		message: MessageIdentifier::new(name),
		content: vec![ContentBlock::Text(TextContent::new(text))],
		senders: Vec::new(),
	});
}

fn order(prompts: &[&str]) -> Update {
	return Update::SessionQueue(QueueUpdate {
		session: SessionIdentifier::new(SESSION),
		prompts: prompts.iter().copied().map(MessageIdentifier::new).collect(),
		reports: Vec::new(),
		paused: None,
	});
}

/// The session as another host finds it in the database.
fn after_a_restart(host: &TestHost) -> SessionSnapshot {
	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);
	let payload: Update = serde_json::from_str(restored.snapshot().payload.text()).expect("the snapshot decodes");

	return snapshot_of(&payload).clone();
}

/// The prompts that wait, each with its text.
fn waiting(snapshot: &SessionSnapshot) -> Vec<(&str, &str)> {
	return snapshot
		.queue
		.prompts
		.iter()
		.map(|prompt| {
			let [ContentBlock::Text(text)] = prompt.content.as_slice() else {
				panic!("the prompt has one text");
			};

			return (prompt.message.as_str(), text.text.as_str());
		})
		.collect();
}

#[tokio::test]
async fn the_prompts_wait_in_their_order_after_a_restart_and_the_queue_is_paused() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create(SESSION);

	for name in ["a", "b", "c"] {
		session.publish(&prompt(name, name));
	}

	session.publish(&prompt("a", "changed"));
	session.publish(&order(&["c", "a"]));

	let snapshot = after_a_restart(&host);

	assert_eq!(waiting(&snapshot), [("c", "c"), ("a", "changed")]);
	assert_eq!(snapshot.queue.paused, Some(QueuePause::HostStopped));
	assert!(snapshot.details.queue_paused, "the index says it before anything reads the queue");
}

#[tokio::test]
async fn a_prompt_of_another_session_keeps_its_sender_after_a_restart_and_in_the_transcript() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create(SESSION);
	let sender = MessageSender { session: SessionIdentifier::new("parent"), purpose: SenderPurpose::Message };

	let Update::SessionQueuedPrompt(joined) = prompt("a", "a") else {
		panic!("the prompt joins the queue");
	};

	session.publish(&Update::SessionQueuedPrompt(QueuedPromptUpdate { senders: vec![sender.clone()], ..joined }));

	// An edit of the person changes what it says, and not who wrote it.
	session.publish(&prompt("a", "changed"));

	let waiting = after_a_restart(&host);

	let Update::SessionMessage(sent) = message(SESSION, "a", "changed") else {
		panic!("the prompt runs");
	};

	session.publish(&Update::SessionMessage(MessageUpdate { senders: vec![sender.clone()], ..sent }));

	let ran = after_a_restart(&host);

	let [TranscriptEntry::Message(message)] = ran.transcript.as_slice() else {
		panic!("the transcript has the prompt: {:?}", ran.transcript);
	};

	assert_eq!(waiting.queue.prompts[0].senders, std::slice::from_ref(&sender));
	assert_eq!(message.senders, [sender]);
}

#[tokio::test]
async fn a_prompt_that_runs_is_in_the_transcript_after_a_restart_and_no_longer_waits() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create(SESSION);

	session.publish(&prompt("a", "a"));
	session.publish(&message(SESSION, "a", "a"));

	let snapshot = after_a_restart(&host);

	assert_eq!(messages(&snapshot.transcript), [("a".to_owned(), "a".to_owned())]);
	assert!(snapshot.queue.is_empty());
	assert_eq!((snapshot.queue.paused, snapshot.details.queue_paused), (None, false));
}

#[tokio::test]
async fn a_queue_that_could_not_be_saved_is_saved_with_the_next_update() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create(SESSION);
	let connection = Connection::open(host.database()).expect("the database opens");

	session.publish(&prompt("a", "a"));

	connection
		.execute_batch(
			"CREATE TRIGGER full BEFORE INSERT ON queued_prompts BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
		)
		.expect("the trigger is made");

	session.publish(&prompt("b", "b"));
	session.publish(&order(&["b"]));

	let before = after_a_restart(&host);

	connection.execute_batch("DROP TRIGGER full").expect("the trigger goes");
	session.publish(&message(SESSION, "reply", "Hello"));

	let after = after_a_restart(&host);

	assert_eq!(waiting(&before), [("a", "a")]);
	assert_eq!(waiting(&after), [("b", "b")]);
}
