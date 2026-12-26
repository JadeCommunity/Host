use super::support::chunk;
use super::support::details;
use super::support::message;
use super::support::messages;
use super::support::snapshot_of;
use crate::session_store::model::Change;
use crate::session_store::model::SessionContent;
use jade_protocol::ContentBlock;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::TextContent;
use jade_protocol::ThinkingContent;
use jade_protocol::ToolCallCategory;
use jade_protocol::ToolCallIdentifier;
use jade_protocol::ToolCallStatus;
use jade_protocol::ToolCallUpdate;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;

/// The snapshot of `content`, as a client decodes it.
fn snapshot(content: &mut SessionContent) -> SessionSnapshot {
	let payload = content.snapshot(details("model"));
	let update: Update = serde_json::from_str(payload.text()).expect("the snapshot decodes");

	return snapshot_of(&update).clone();
}

fn thinking(text: &str) -> Update {
	return Update::SessionMessageChunk(MessageChunk {
		session: SessionIdentifier::new("model"),
		message: MessageIdentifier::new("reply"),
		role: MessageRole::Assistant,
		content: ContentBlock::Thinking(ThinkingContent::new(text)),
	});
}

fn permission(status: PermissionRequestStatus) -> Update {
	return Update::SessionPermissionRequest(PermissionRequestUpdate {
		session: SessionIdentifier::new("model"),
		request: PermissionRequestIdentifier::new("request"),
		tool_call: None,
		title: "Run a command".to_owned(),
		detail: None,
		characters_left_out: None,
		content: Vec::new(),
		options: Vec::new(),
		status,
		selected_option: None,
		answered_by: None,
	});
}

#[test]
fn chunks_join_the_last_block_of_the_same_type() {
	let mut content = SessionContent::default();

	content.apply(&thinking("Let me "));
	content.apply(&thinking("think"));
	content.apply(&chunk("model", "reply", "Hel"));
	content.apply(&chunk("model", "reply", "lo"));

	let snapshot = snapshot(&mut content);

	let Some(TranscriptEntry::Message(reply)) = snapshot.transcript.first() else {
		panic!("the transcript holds the reply: {:?}", snapshot.transcript);
	};

	assert_eq!(
		reply.content,
		[ContentBlock::Thinking(ThinkingContent::new("Let me think")), ContentBlock::Text(TextContent::new("Hello"))]
	);
}

#[test]
fn a_message_keeps_its_place_when_it_changes() {
	let mut content = SessionContent::default();

	let first = content.apply(&message("model", "first", "One"));
	content.apply(&message("model", "second", "Two"));
	let changed = content.apply(&message("model", "first", "One, again"));

	let transcript = messages(&snapshot(&mut content).transcript);

	assert_eq!(first, Change::Entry(0));
	assert_eq!(changed, Change::Entry(0));
	assert_eq!(transcript, [("first".to_owned(), "One, again".to_owned()), ("second".to_owned(), "Two".to_owned())]);
}

#[test]
fn a_new_tool_call_takes_the_defaults_for_what_its_update_leaves_out() {
	let mut content = SessionContent::default();

	content.apply(&Update::SessionToolCall(ToolCallUpdate {
		session: SessionIdentifier::new("model"),
		tool_call: ToolCallIdentifier::new("read"),
		parent: Some(ToolCallIdentifier::new("script")),
		title: Some("Read a file".to_owned()),
		command: None,
		category: None,
		status: None,
		content: None,
		locations: None,
		started_session: None,
	}));

	content.apply(&Update::SessionToolCall(ToolCallUpdate {
		session: SessionIdentifier::new("model"),
		tool_call: ToolCallIdentifier::new("read"),
		parent: None,
		title: None,
		command: None,
		category: None,
		status: Some(ToolCallStatus::Completed),
		content: None,
		locations: None,
		started_session: None,
	}));

	let snapshot = snapshot(&mut content);

	let Some(TranscriptEntry::ToolCall(tool_call)) = snapshot.transcript.first() else {
		panic!("the transcript holds the tool call: {:?}", snapshot.transcript);
	};

	assert_eq!(tool_call.parent, Some(ToolCallIdentifier::new("script")));
	assert_eq!(tool_call.title, "Read a file");
	assert_eq!(tool_call.command, None);
	assert_eq!(tool_call.category, ToolCallCategory::Other);
	assert_eq!(tool_call.status, ToolCallStatus::Completed);
}

#[test]
fn a_permission_request_waits_until_it_is_answered() {
	let mut content = SessionContent::default();

	content.apply(&permission(PermissionRequestStatus::Pending));
	let waiting = snapshot(&mut content).permission_requests.len();

	content.apply(&permission(PermissionRequestStatus::Answered));

	assert_eq!(waiting, 1);
	assert_eq!(snapshot(&mut content).permission_requests, []);
}

/// The snapshot borrows the transcript while the host writes it.
#[test]
fn a_snapshot_leaves_the_transcript_where_it_was() {
	let mut content = SessionContent::default();
	content.apply(&message("model", "first", "One"));

	let before = snapshot(&mut content);
	content.apply(&chunk("model", "first", ", and more"));
	let after = snapshot(&mut content);

	assert_eq!(messages(&before.transcript), [("first".to_owned(), "One".to_owned())]);
	assert_eq!(messages(&after.transcript), [("first".to_owned(), "One, and more".to_owned())]);
}
