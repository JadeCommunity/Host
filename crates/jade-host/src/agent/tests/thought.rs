//! The host keeps when a thought started and when its last piece came, also
//! after a restart (T-0181).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::support::Fixture;
use crate::agent::identifier::now;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

const REPLY: &str = "reply";

/// Prints an update of the message `REPLY` with `content`, a piece or the whole.
fn reply(kind: &str, content: &Value) -> Value {
	let update = json!({ "kind": kind, "message": REPLY, "role": "assistant", "content": content });

	return print(&json!({ "type": "update", "update": update }));
}

/// The content of the message `REPLY` that a client builds from `updates`.
fn content_of(updates: &[Update]) -> Vec<ContentBlock> {
	let mut content = Vec::new();

	for update in updates {
		match update {
			Update::SessionMessageChunk(chunk) => chunk.content.append_to(&mut content),
			Update::SessionMessage(message) if message.message == MessageIdentifier::new(REPLY) => {
				content = message.content.clone().unwrap_or_default();
			}
			_ => {}
		}
	}

	return content;
}

fn content_in(snapshot: &SessionSnapshot) -> &[ContentBlock] {
	return snapshot
		.transcript
		.iter()
		.find_map(|entry| {
			return match entry {
				TranscriptEntry::Message(message) if message.identifier.as_str() == REPLY => Some(&message.content),
				_ => None,
			};
		})
		.expect("the transcript has the reply");
}

#[tokio::test]
async fn a_thought_loaded_after_a_restart_keeps_the_time_that_it_took() {
	let script = json!({
		"prompt": [
			reply("session/messageChunk", &json!({ "type": "thinking", "text": "Let me " })),
			json!({ "sleep": 300 }),
			reply("session/messageChunk", &json!({ "type": "thinking", "text": "see" })),
			reply("session/messageChunk", &json!({ "type": "text", "text": "Yes" })),
			reply(
				"session/message",
				&json!([{ "type": "thinking", "text": "Let me see." }, { "type": "text", "text": "Yes." }]),
			),
			done("turnEnded"),
		],
	});

	let mut fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let before = now();
	client.prompt(&session.identifier, "Think").await.expect("the prompt is sent");
	let live = content_of(&client.updates_until(ends_turn).await);
	let after = now();

	let [ContentBlock::Thinking(thought), ContentBlock::Text(answer)] = live.as_slice() else {
		panic!("the reply has a thought and an answer: {live:?}");
	};

	let started_at = thought.started_at.expect("the thought has its start");
	let ended_at = thought.ended_at.expect("the thought has its end");

	assert_eq!((thought.text.as_str(), answer.text.as_str()), ("Let me see.", "Yes."));
	assert!(before <= started_at && started_at < ended_at && ended_at <= after, "{thought:?}");

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	client.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let Update::SessionSnapshot(snapshot) = client.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	assert_eq!(content_in(&snapshot), live, "the snapshot has the times that the clients saw");
}
