//! A client reads the whole command of a tool call, also after a restart
//! (T-0201).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::support::Client;
use super::support::Fixture;
use jade_protocol::SessionIdentifier;
use jade_protocol::ToolCall;
use jade_protocol::ToolCallCommand;
use jade_protocol::ToolCallStatus;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

/// Prints an update of the tool call `run` with `members`.
fn tool_call(members: &Value) -> Value {
	let mut update = members.clone();
	update["kind"] = json!("session/toolCall");
	update["toolCall"] = json!("run");

	return print(&json!({ "type": "update", "update": update }));
}

/// The tool call in a snapshot of `session`.
async fn tool_call_in_snapshot(client: &mut Client, session: &SessionIdentifier) -> ToolCall {
	client.subscribe_from(&format!("session/{session}"), None).await;

	let Update::SessionSnapshot(snapshot) = client.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	return snapshot
		.transcript
		.into_iter()
		.find_map(|entry| {
			return match entry {
				TranscriptEntry::ToolCall(tool_call) => Some(tool_call),
				_ => None,
			};
		})
		.expect("the transcript has the tool call");
}

#[tokio::test]
async fn a_command_loaded_after_a_restart_is_whole() {
	let text = "cd /work\ncargo test 2>&1 |\n\ttail -5\n";

	let script = json!({
		"prompt": [
			tool_call(&json!({
				"title": "Run the tests",
				"command": { "text": text, "description": "Run the tests" },
				"status": "running",
			})),
			tool_call(&json!({ "status": "completed" })),
			done("turnEnded"),
		],
	});

	let mut fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Test it").await.expect("the prompt is sent");
	client.updates_until(ends_turn).await;

	let live = tool_call_in_snapshot(&mut fixture.client().await, &session.identifier).await;

	drop(client);
	fixture.restart().await;

	let restored = tool_call_in_snapshot(&mut fixture.client().await, &session.identifier).await;

	let command = ToolCallCommand {
		text: text.to_owned(),
		description: Some("Run the tests".to_owned()),
		characters_left_out: None,
	};

	assert_eq!((live.command.as_ref(), &live.status), (Some(&command), &ToolCallStatus::Completed));
	assert_eq!(restored, live);
}
