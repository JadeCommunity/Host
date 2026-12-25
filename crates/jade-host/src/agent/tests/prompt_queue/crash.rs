//! A host that crashes. A prompt is never lost and never sent twice.
//!
//! The host moves a prompt from the queue to the transcript and starts its turn
//! in one write, and gives it to the agent after that. Nothing is written when
//! the agent got it, so the database says the same before and after that moment.

use super::support::QueuedSession;
use super::support::finishing;
use super::support::script;
use super::support::sent;
use super::support::text;
use super::support::waiting;
use crate::agent::tests::pictures::image;
use crate::agent::tests::pictures::png;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::StopReason;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// The length of the header of a write-ahead log, and of the header of each of
/// its frames (<https://sqlite.org/fileformat2.html#walformat>).
const LOG_HEADER: usize = 32;
const FRAME_HEADER: usize = 24;

fn number_at(bytes: &[u8], position: usize) -> u32 {
	return u32::from_be_bytes(bytes[position..position + 4].try_into().expect("four bytes"));
}

/// Where each transaction ends in a write-ahead log. A frame that ends one has
/// the size of the database in its header.
fn ends_of_transactions(log: &[u8]) -> Vec<usize> {
	let page = usize::try_from(number_at(log, 8)).expect("the size of a page");
	let frame = FRAME_HEADER + page;

	return (LOG_HEADER..log.len())
		.step_by(frame)
		.filter(|start| return number_at(log, start + 4) != 0)
		.map(|start| return start + frame)
		.collect();
}

/// The prompts of the person in a session, as a database has them.
struct Kept {
	waiting: Vec<MessageIdentifier>,
	sent: Vec<MessageIdentifier>,

	/// The message of the turn that runs.
	running: Option<MessageIdentifier>,

	/// The images that the prompts name, and those that the database has.
	named: BTreeSet<String>,
	stored: BTreeSet<String>,
}

/// What a host finds in `folder`, or nothing before the session was there.
fn kept(folder: &Path) -> Option<Kept> {
	let path = folder.join(DATABASE_FILE_NAME);
	let store = SessionStore::open(&path).expect("the store opens");
	let session = store.sessions().expect("the sessions read").pop()?;
	let cache = store.cache(&session.details.identifier).expect("the cache reads");

	let prompts = cache.transcript.iter().filter_map(|entry| {
		return match entry {
			TranscriptEntry::Message(message) if message.role == MessageRole::User => Some(message),
			_ => None,
		};
	});

	let sent: Vec<_> = prompts.clone().map(|message| return message.identifier.clone()).collect();

	let named = prompts
		.flat_map(|message| return &message.content)
		.chain(cache.queue.iter().flat_map(|prompt| return &prompt.content))
		.filter_map(|block| {
			return match block {
				ContentBlock::Image(image) => Some(image.image.to_string()),
				_ => None,
			};
		})
		.collect();

	let stored = Connection::open(&path)
		.expect("the database opens")
		.prepare("SELECT identifier FROM images")
		.expect("the statement is right")
		.query_map([], |row| return row.get(0))
		.expect("the images read")
		.collect::<Result<_, _>>()
		.expect("the images read");

	let running = (cache.extras.turn.state != TurnState::Idle)
		.then(|| return cache.extras.turn_times.last().map(|times| return times.prompt.clone()))
		.flatten();

	return Some(Kept {
		waiting: cache.queue.iter().map(|prompt| return prompt.message.clone()).collect(),
		sent,
		running,
		named,
		stored,
	});
}

/// Runs a queue that changes in every way, and then looks at the database as a
/// crash after each of its writes would leave it.
#[tokio::test]
async fn a_crash_after_any_write_leaves_each_prompt_in_the_queue_or_in_the_transcript() {
	let options = json!({ "type": "options", "model": "large", "images": { "mediaTypes": ["image/png"] } });
	let mut script = script(&done("turnEnded"));
	script["prompt"] = json!([{ "keep": "kept.jsonl" }, print(&options), print(&json!({ "type": "ask" }))]);

	let mut queue = QueuedSession::new(&script).await;
	let with_image = |caption: &str| -> Value {
		return json!([{ "type": "text", "text": caption }, image("image/png", &png(1, 1, 0))]);
	};

	let mut messages = vec![queue.prompt("first").await.message];
	queue.until_asked().await;

	for prompt in [with_image("A"), with_image("B"), text("C"), with_image("D"), text("E")] {
		messages.push(queue.send(&prompt).await.expect("the prompt waits").message);
	}

	let [first, pictured, edited, urgent, removed, moved] = messages.as_slice() else {
		panic!("six prompts were sent");
	};

	queue.call_ok("queue/remove", json!({ "message": removed })).await;
	queue
		.call_ok("queue/edit", json!({ "message": edited, "content": text("changed") }))
		.await;

	queue
		.call_ok("queue/move", json!({ "message": moved, "before": pictured }))
		.await;

	// `moved` follows the first turn, `urgent` cancels the turn of `moved`, and then the other two follow.
	queue.finish().await;
	queue.until_asked().await;
	queue.call_ok("queue/send_now", json!({ "message": urgent })).await;

	for _ in 0..2 {
		queue.until_asked().await;
		queue.finish().await;
	}

	queue.until_asked().await;
	queue.finish().await;
	queue.until_rest().await;

	let database = queue.fixture.session_folders().with_file_name(DATABASE_FILE_NAME);
	let log = fs::read(database.with_extension("sqlite-wal")).expect("the write-ahead log reads");
	let ends = ends_of_transactions(&log);

	let mut found: BTreeSet<MessageIdentifier> = BTreeSet::new();
	let mut sent_before = Vec::new();
	let mut takes = 0;

	for end in &ends {
		let folder = tempfile::tempdir().expect("a temporary folder");
		let copy = folder.path().join(DATABASE_FILE_NAME);

		fs::copy(&database, &copy).expect("the database is copied");
		fs::write(copy.with_extension("sqlite-wal"), &log[..*end]).expect("the log is copied");

		let Some(kept) = kept(folder.path()) else {
			continue;
		};

		assert!(kept.sent.starts_with(&sent_before), "a prompt that was sent stays so");

		if kept.sent.len() > sent_before.len() {
			takes += 1;

			assert_eq!(kept.sent.len(), sent_before.len() + 1);
			assert_eq!(kept.running.as_ref(), kept.sent.last(), "the turn starts with the same write");
		}

		for prompt in &found {
			let places = [&kept.waiting, &kept.sent].map(|place| return place.contains(prompt));

			assert!(
				places[0] != places[1] || (prompt == removed && !places[0]),
				"{prompt} is in one place: {places:?}"
			);
		}

		assert_eq!(kept.named, kept.stored, "the images come and go with their prompts");

		found.extend(kept.waiting.into_iter().chain(kept.sent.iter().cloned()));
		sent_before = kept.sent;
	}

	assert!(ends.len() > 30, "the log has every write: {}", ends.len());
	assert_eq!(takes, 5);
	assert_eq!(found, messages.iter().cloned().collect());
	assert_eq!(&sent_before, &[first, moved, urgent, pictured, edited].map(Clone::clone));
	assert_eq!(queue.prompts_of_agents(), ["first", "E", "C", "A", "changed"]);
}

#[tokio::test]
async fn a_prompt_that_the_agent_got_before_a_crash_is_not_sent_again() {
	let (mut queue, _) = QueuedSession::with_prompts(&finishing(), &["A", "B"]).await;

	queue.finish().await;
	queue.until_asked().await;

	let crashed = queue.fixture.crash_and_restart().await;
	let snapshot = queue.follow_again().await;

	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert_eq!(sent(&snapshot), ["first", "A"]);
	assert_eq!(waiting(&snapshot.queue), ["B"]);
	assert_eq!(snapshot.queue.paused, Some(QueuePause::HostStopped));
	assert!(!queue.fixture.sessions.has_agent(&queue.session), "nothing runs until a person continues it");

	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;
	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "A", "B"]);
	assert_eq!(queue.queue, PromptQueue::default());

	drop(crashed);
}
