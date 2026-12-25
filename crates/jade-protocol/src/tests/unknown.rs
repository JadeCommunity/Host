//! A receiver ignores what a later version adds, and reads what an earlier
//! one leaves out (D-0071).

use super::TestResult;
use super::samples;
use crate::Agent;
use crate::AgentModel;
use crate::ConfigurationOptionChoice;
use crate::ContentBlock;
use crate::ContextPart;
use crate::ContextPartKind;
use crate::HostStatusResult;
use crate::Message;
use crate::MessageIdentifier;
use crate::MessageRole;
use crate::PermissionRequest;
use crate::PlanEntry;
use crate::PromptContent;
use crate::SessionIdentifier;
use crate::SessionPromptParameters;
use crate::SessionSnapshot;
use crate::StopReason;
use crate::SubscriptionIdentifier;
use crate::SubscriptionUpdate;
use crate::TextContent;
use crate::ThinkingContent;
use crate::ToolCall;
use crate::TranscriptEntry;
use crate::TranscriptMessage;
use crate::TurnState;
use crate::TurnUpdate;
use crate::Update;
use crate::Usage;
use crate::method::Method;
use crate::method::SessionPrompt;
use serde_json::json;

#[test]
fn a_message_with_fields_this_version_does_not_define_decodes() -> TestResult {
	let text = json!({
		"jsonrpc": "2.0",
		"method": "subscription/update",
		"addedLater": true,
		"params": {
			"subscription": 3,
			"sequence": 41,
			"addedLater": "on the parameters",
			"payload": {
				"kind": "session/messageChunk",
				"session": "s1",
				"message": "m1",
				"role": "assistant",
				"addedLater": [1, 2],
				"content": { "type": "text", "text": "Hello", "addedLater": { "deep": true } },
			},
		},
	})
	.to_string();

	let Message::Notification(notification) = Message::parse(&text)? else {
		panic!("a notification was expected");
	};

	let update: SubscriptionUpdate = serde_json::from_value(notification.parameters.ok_or("no parameters")?)?;

	assert_eq!(update.subscription, SubscriptionIdentifier(3));
	assert_eq!(update.sequence, 41);

	let Update::SessionMessageChunk(chunk) = update.payload else {
		panic!("a message chunk was expected, got {:?}", update.payload);
	};

	assert_eq!(chunk.session.as_str(), "s1");
	assert_eq!(chunk.message.as_str(), "m1");
	assert_eq!(chunk.role, MessageRole::Assistant);
	assert_eq!(chunk.content, ContentBlock::Text(TextContent::new("Hello")));

	return Ok(());
}

#[test]
fn parameters_with_fields_this_version_does_not_define_decode() -> TestResult {
	let parameters = json!({
		"session": "s1",
		"prompt": [{ "type": "text", "text": "Hi" }],
		"images": [],
	});

	let decoded: <SessionPrompt as Method>::Parameters = serde_json::from_value(parameters)?;

	let expected = SessionPromptParameters {
		session: SessionIdentifier::new("s1"),
		prompt: vec![PromptContent::Text(TextContent::new("Hi"))],
	};

	assert_eq!(decoded, expected);

	return Ok(());
}

#[test]
fn the_status_of_a_host_that_does_not_say_what_its_sessions_do_decodes() -> TestResult {
	let status: HostStatusResult = serde_json::from_value(json!({
		"version": "0.1.0",
		"stateDirectory": "/state",
		"socket": "/state/host.sock",
		"loadedPlugins": [],
		"failedPlugins": [],
		"configurationProblems": [],
		"environmentCaptured": true,
	}))?;

	assert_eq!(status.sessions, None);

	return Ok(());
}

#[test]
fn an_update_of_an_unknown_kind_decodes_with_its_sequence_number() -> TestResult {
	let parameters = json!({
		"subscription": 3,
		"sequence": 42,
		"payload": { "kind": "session/terminal", "session": "s1", "output": { "bytes": 12 } },
	});

	let update: SubscriptionUpdate = serde_json::from_value(parameters.clone())?;

	assert_eq!(update.sequence, 42);

	let Update::Unknown(unknown) = &update.payload else {
		panic!("the unknown variant was expected, got {:?}", update.payload);
	};

	assert_eq!(unknown.tag, "session/terminal");
	assert_eq!(unknown.fields.get("output"), Some(&json!({ "bytes": 12 })));
	assert_eq!(update.payload.tag(), "session/terminal");
	assert_eq!(serde_json::to_value(&update)?, parameters);

	return Ok(());
}

#[test]
fn a_string_this_version_does_not_know_decodes_to_unknown() -> TestResult {
	let update: Update = serde_json::from_value(json!({
		"kind": "session/turn",
		"session": "s1",
		"state": "paused",
		"stopReason": "budgetExhausted",
	}))?;

	let expected = Update::SessionTurn(TurnUpdate {
		session: SessionIdentifier::new("s1"),
		state: TurnState::Unknown("paused".to_owned()),
		stop_reason: Some(StopReason::Unknown("budgetExhausted".to_owned())),
		times: None,
	});

	assert_eq!(update, expected);

	return Ok(());
}

#[test]
fn a_turn_and_a_snapshot_of_a_host_without_turn_times_decode() -> TestResult {
	let update: Update =
		serde_json::from_value(json!({ "kind": "session/turn", "session": "s1", "state": "running" }))?;

	let expected = Update::SessionTurn(TurnUpdate {
		session: SessionIdentifier::new("s1"),
		state: TurnState::Running,
		stop_reason: None,
		times: None,
	});

	let mut snapshot = serde_json::to_value(samples::session_snapshot())?;
	snapshot
		.as_object_mut()
		.ok_or("a snapshot is an object")?
		.remove("turnTimes")
		.ok_or("the sample has turn times")?;

	let snapshot: SessionSnapshot = serde_json::from_value(snapshot)?;

	assert_eq!(update, expected);
	assert_eq!(snapshot.turn_times, []);

	return Ok(());
}

#[test]
fn a_plan_entry_of_a_host_without_identifiers_decodes_and_encodes_without_one() -> TestResult {
	let stored = json!({ "content": "Read the files", "priority": "medium", "status": "pending" });
	let entry: PlanEntry = serde_json::from_value(stored.clone())?;

	assert_eq!(entry.identifier, None);
	assert_eq!(serde_json::to_value(&entry)?, stored);

	return Ok(());
}

#[test]
fn an_agent_of_a_host_that_lists_no_models_decodes_with_none() -> TestResult {
	let listed = json!({
		"identifier": "pi",
		"name": "Pi",
		"plugin": "pi",
		"state": "installed",
		"version": "1.8.0",
	});

	let agent: Agent = serde_json::from_value(listed.clone())?;

	assert_eq!(agent.models, []);
	assert_eq!(serde_json::to_value(&agent)?, listed);

	return Ok(());
}

#[test]
fn a_model_of_a_host_without_images_decodes_and_encodes_without_them() -> TestResult {
	let listed = json!({ "value": "opus", "name": "Opus" });

	let model: AgentModel = serde_json::from_value(listed.clone())?;
	let choice: ConfigurationOptionChoice = serde_json::from_value(listed.clone())?;

	assert_eq!(model.images, None);
	assert_eq!(serde_json::to_value(&model)?, listed);
	assert_eq!(choice.images, None);
	assert_eq!(serde_json::to_value(&choice)?, listed);

	return Ok(());
}

#[test]
fn what_an_earlier_host_kept_of_a_session_decodes_and_encodes_the_same() -> TestResult {
	let usage = json!({ "usedTokens": 12, "contextWindow": 200 });
	let thought = json!({ "type": "thinking", "text": "Let me see" });
	let tool_call = json!({
		"identifier": "t1",
		"title": "Run ls",
		"category": "execute",
		"status": "completed",
		"content": [],
		"locations": [],
	});

	let decoded_usage: Usage = serde_json::from_value(usage.clone())?;
	let decoded_thought: ContentBlock = serde_json::from_value(thought.clone())?;
	let decoded_tool_call: ToolCall = serde_json::from_value(tool_call.clone())?;

	assert_eq!(decoded_usage.parts, []);
	assert_eq!(decoded_thought, ContentBlock::Thinking(ThinkingContent::new("Let me see")));
	assert_eq!((&decoded_tool_call.parent, &decoded_tool_call.command), (&None, &None));

	assert_eq!(serde_json::to_value(&decoded_usage)?, usage);
	assert_eq!(serde_json::to_value(&decoded_thought)?, thought);
	assert_eq!(serde_json::to_value(&decoded_tool_call)?, tool_call);

	return Ok(());
}

/// A host from before T-0186 kept requests without what they approve, and a
/// client from before it gets nothing new when a request says nothing more.
#[test]
fn a_permission_request_without_content_decodes_and_encodes_as_before() -> TestResult {
	let request = json!({
		"identifier": "r1",
		"toolCall": "t1",
		"title": "Edit notes.txt",
		"options": [{ "identifier": "allow", "name": "Allow", "kind": "allowOnce" }],
		"status": "pending",
	});

	let decoded: PermissionRequest = serde_json::from_value(request.clone())?;

	assert_eq!(decoded.detail, None);
	assert_eq!(decoded.content, []);
	assert_eq!(serde_json::to_value(&decoded)?, request);

	return Ok(());
}

#[test]
fn a_part_of_a_kind_that_a_later_version_adds_keeps_its_name_and_its_tokens() -> TestResult {
	let part: ContextPart = serde_json::from_value(json!({ "kind": "memories", "name": "Memories", "tokens": 400 }))?;

	let expected = ContextPart {
		kind: ContextPartKind::Unknown("memories".to_owned()),
		name: Some("Memories".to_owned()),
		tokens: 400,
		estimated: false,
	};

	assert_eq!(part, expected);

	return Ok(());
}

#[test]
fn a_content_block_of_an_unknown_type_decodes_to_unknown() -> TestResult {
	let block: ContentBlock = serde_json::from_value(json!({ "type": "audio", "mimeType": "audio/ogg" }))?;

	assert_eq!(block.tag(), "audio");
	assert!(matches!(block, ContentBlock::Unknown(_)));

	return Ok(());
}

#[test]
fn a_known_kind_that_does_not_decode_is_an_error() {
	let result = serde_json::from_value::<Update>(json!({ "kind": "session/turn", "session": "s1" }));

	let error = result.expect_err("a turn update needs a state");
	assert!(error.to_string().contains("state"), "{error}");
}

#[test]
fn an_update_without_a_kind_is_an_error() {
	let result = serde_json::from_value::<Update>(json!({ "session": "s1" }));

	assert!(result.is_err());
}

#[test]
fn a_union_decodes_wherever_its_tag_is() -> TestResult {
	let known = "{ \"content\": [{ \"text\": \"Hi\", \"type\": \"text\" }], \"identifier\": \"m1\", \"type\": \"message\", \"role\": \"user\" }";
	let entry: TranscriptEntry = serde_json::from_str(known)?;

	let expected = TranscriptEntry::Message(TranscriptMessage {
		identifier: MessageIdentifier::new("m1"),
		role: MessageRole::User,
		content: vec![ContentBlock::Text(TextContent::new("Hi"))],
		senders: Vec::new(),
	});

	let unknown = "{ \"first\": { \"deep\": [1, 2] }, \"type\": \"terminal\", \"last\": 1.5 }";
	let other: TranscriptEntry = serde_json::from_str(unknown)?;

	assert_eq!(entry, expected);
	assert_eq!(serde_json::to_value(&other)?, serde_json::from_str::<serde_json::Value>(unknown)?);

	return Ok(());
}

#[test]
fn a_tag_that_is_not_a_string_is_an_error() {
	assert!(serde_json::from_value::<Update>(json!({ "kind": 1, "session": "s1" })).is_err());
}
