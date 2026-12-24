//! The rules of a session, on recorded updates and no connection.

use super::support::SNAPSHOT;
use super::support::TestResult;
use super::support::live;
use super::support::message;
use super::support::snapshot;
use super::support::state;
use super::support::tool_call;
use super::support::update;
use super::support::value;
use crate::Ask;
use crate::AskKey;
use crate::SessionStatus;
use crate::SubscriptionError;
use crate::session::SessionReading;
use crate::session::keeper::Outcome;
use crate::session::keeper::SessionKeeper;
use crate::session::keeper::fail;
use jade_protocol::ContentBlock;
use jade_protocol::MessageRole;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PlanEntryStatus;
use jade_protocol::QuestionStatus;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::ToolCallCategory;
use jade_protocol::ToolCallStatus;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

const CHANGED: Outcome = Outcome { changed: true, gap: false };
const UNCHANGED: Outcome = Outcome { changed: false, gap: false };
const GAP: Outcome = Outcome { changed: false, gap: true };

fn text(text: &str) -> ContentBlock {
	return ContentBlock::Text(TextContent::new(text));
}

fn thinking(text: &str) -> ContentBlock {
	return ContentBlock::Thinking(TextContent::new(text));
}

#[test]
fn a_session_starts_loading_and_empty() {
	let reading = SessionReading::empty();
	let keeper = SessionKeeper::new();

	assert_eq!(reading.state, None);
	assert_eq!(reading.status, SessionStatus::Loading);
	assert_eq!(keeper.sequence(), None);
}

#[test]
fn a_snapshot_gives_the_state_and_the_sequence_number() -> TestResult {
	let mut keeper = SessionKeeper::new();
	let mut reading = SessionReading::empty();

	let outcome = keeper.receive(&mut reading, 20, snapshot()?);

	assert_eq!(outcome, CHANGED);
	assert_eq!(reading.status, SessionStatus::Ready);
	assert_eq!(keeper.sequence(), Some(20));

	let state = state(&reading)?;
	assert_eq!(state.details.title.as_deref(), Some("Fix the build"));
	assert_eq!(state.transcript.len(), 4);
	assert_eq!(state.plan.entries.len(), 2);
	assert_eq!(state.configuration_options.len(), 1);
	assert_eq!(state.slash_commands[0].name, "compact");
	assert_eq!(state.usage.used_tokens, Some(1200));
	assert_eq!(state.turn.state, TurnState::Running);

	return Ok(());
}

#[test]
fn a_snapshot_replaces_the_state_and_sets_the_sequence_number() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(
			json!({ "kind": "session/message", "session": "session-1", "message": "message-3", "role": "user", "content": [] }),
		)?,
	);

	assert_eq!(state(&reading)?.transcript.len(), 5);

	let mut replacement = value(SNAPSHOT)?;
	replacement["transcript"] = json!([]);
	replacement["plan"] = json!({ "entries": [] });
	replacement["turn"] = json!({ "state": "idle", "stopReason": "turnEnded" });

	let outcome = keeper.receive(&mut reading, 90, update(replacement)?);

	assert_eq!(outcome, CHANGED);
	assert_eq!(keeper.sequence(), Some(90));
	assert_eq!(state(&reading)?.transcript, []);
	assert_eq!(state(&reading)?.plan.entries, []);
	assert_eq!(state(&reading)?.turn.stop_reason, Some(StopReason::TurnEnded));

	// The next update is the one after the snapshot.
	let next = update(json!({ "kind": "session/plan", "session": "session-1", "entries": [] }))?;
	assert_eq!(keeper.receive(&mut reading, 91, next), UNCHANGED);
	assert_eq!(keeper.sequence(), Some(91));

	return Ok(());
}

#[test]
fn the_same_snapshot_again_changes_nothing() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	assert_eq!(keeper.receive(&mut reading, 20, snapshot()?), UNCHANGED);

	return Ok(());
}

#[test]
fn an_update_that_leaves_a_field_out_keeps_it() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let outcome = keeper.receive(
		&mut reading,
		21,
		update(
			json!({ "kind": "session/toolCall", "session": "session-1", "toolCall": "tool-1", "status": "completed" }),
		)?,
	);

	assert_eq!(outcome, CHANGED);

	let held = tool_call(&reading, "tool-1")?;
	assert_eq!(held.status, ToolCallStatus::Completed);
	assert_eq!(held.title, "Run cargo test");
	assert_eq!(held.category, ToolCallCategory::Execute);
	assert_eq!(held.content, [text("running 3 tests")]);
	assert_eq!(held.locations, ["/work/project/Cargo.toml"]);

	return Ok(());
}

#[test]
fn an_update_that_gives_a_field_replaces_it() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/toolCall",
			"session": "session-1",
			"toolCall": "tool-1",
			"title": "Run cargo nextest",
			"content": [{ "type": "text", "text": "3 passed" }],
			"locations": []
		}))?,
	);

	let held = tool_call(&reading, "tool-1")?;
	assert_eq!(held.title, "Run cargo nextest");
	assert_eq!(held.content, [text("3 passed")]);
	assert_eq!(held.locations, [] as [String; 0]);
	assert_eq!(held.status, ToolCallStatus::Running);

	return Ok(());
}

#[test]
fn a_new_tool_call_takes_the_defaults_for_what_it_leaves_out() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({ "kind": "session/toolCall", "session": "session-1", "toolCall": "tool-2" }))?,
	);

	let held = tool_call(&reading, "tool-2")?;
	assert_eq!(held.title, "");
	assert_eq!(held.category, ToolCallCategory::Other);
	assert_eq!(held.status, ToolCallStatus::Pending);
	assert_eq!(held.content, []);
	assert_eq!(held.locations, [] as [String; 0]);

	let position = state(&reading)?.transcript.iter().position(
		|entry| return matches!(entry, TranscriptEntry::ToolCall(call) if call.identifier.as_str() == "tool-2"),
	);

	assert_eq!(position, Some(4), "a new tool call goes last");

	return Ok(());
}

#[test]
fn a_tool_call_update_that_changes_nothing_tells_nobody() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let outcome = keeper.receive(
		&mut reading,
		21,
		update(
			json!({ "kind": "session/toolCall", "session": "session-1", "toolCall": "tool-1", "status": "running" }),
		)?,
	);

	assert_eq!(outcome, UNCHANGED);
	assert_eq!(keeper.sequence(), Some(21), "the update still counts in the sequence");

	return Ok(());
}

#[test]
fn a_message_update_replaces_the_content_and_keeps_it_when_left_out() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/message",
			"session": "session-1",
			"message": "message-2",
			"role": "assistant",
			"content": [{ "type": "text", "text": "Done." }]
		}))?,
	);

	assert_eq!(message(&reading, "message-2")?.content, [text("Done.")]);

	let outcome = keeper.receive(
		&mut reading,
		22,
		update(
			json!({ "kind": "session/message", "session": "session-1", "message": "message-2", "role": "assistant" }),
		)?,
	);

	assert_eq!(outcome, UNCHANGED);
	assert_eq!(message(&reading, "message-2")?.content, [text("Done.")]);

	return Ok(());
}

#[test]
fn a_new_message_without_content_is_empty() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({ "kind": "session/message", "session": "session-1", "message": "message-3", "role": "user" }))?,
	);

	assert_eq!(message(&reading, "message-3")?.content, []);
	assert_eq!(message(&reading, "message-3")?.role, MessageRole::User);

	return Ok(());
}

#[test]
fn a_chunk_appends_to_the_last_block_of_the_same_type() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	for (sequence, piece) in [(21, "the "), (22, "tests")] {
		keeper.receive(
			&mut reading,
			sequence,
			update(json!({
				"kind": "session/messageChunk",
				"session": "session-1",
				"message": "message-2",
				"role": "assistant",
				"content": { "type": "text", "text": piece }
			}))?,
		);
	}

	assert_eq!(message(&reading, "message-2")?.content, [text("Running the tests")]);

	return Ok(());
}

#[test]
fn a_chunk_of_another_type_starts_a_new_block() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	for (sequence, block) in [
		(21, json!({ "type": "thinking", "text": "Hmm. " })),
		(22, json!({ "type": "thinking", "text": "Yes." })),
		(23, json!({ "type": "text", "text": "Ok" })),
	] {
		keeper.receive(
			&mut reading,
			sequence,
			update(json!({
				"kind": "session/messageChunk",
				"session": "session-1",
				"message": "message-2",
				"role": "assistant",
				"content": block
			}))?,
		);
	}

	assert_eq!(message(&reading, "message-2")?.content, [text("Running "), thinking("Hmm. Yes."), text("Ok")]);

	return Ok(());
}

#[test]
fn a_chunk_of_a_message_that_does_not_exist_adds_it() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/messageChunk",
			"session": "session-1",
			"message": "message-3",
			"role": "assistant",
			"content": { "type": "text", "text": "Hel" }
		}))?,
	);

	assert_eq!(message(&reading, "message-3")?.content, [text("Hel")]);
	assert_eq!(message(&reading, "message-3")?.role, MessageRole::Assistant);

	return Ok(());
}

#[test]
fn a_diff_is_added_and_then_replaced_in_place() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/diff",
			"session": "session-1",
			"diff": "diff-1",
			"path": "/work/project/src/lib.rs",
			"newText": "fn newer() {}"
		}))?,
	);

	let transcript = &state(&reading)?.transcript;
	assert_eq!(transcript.len(), 4);

	let TranscriptEntry::Diff(diff) = &transcript[3] else {
		return Err("the diff is not the last entry".into());
	};

	assert_eq!(diff.new_text, "fn newer() {}");
	assert_eq!(diff.old_text, None, "a diff is replaced whole");
	assert_eq!(diff.tool_call, None);

	return Ok(());
}

#[test]
fn the_plan_is_replaced_whole() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/plan",
			"session": "session-1",
			"entries": [{ "content": "Ship it", "priority": "low", "status": "completed" }]
		}))?,
	);

	let entries = &state(&reading)?.plan.entries;
	assert_eq!(entries.len(), 1);
	assert_eq!(entries[0].content, "Ship it");
	assert_eq!(entries[0].status, PlanEntryStatus::Completed);

	return Ok(());
}

#[test]
fn the_options_commands_and_usage_are_replaced_whole() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({ "kind": "session/configurationOptions", "session": "session-1", "configurationOptions": [] }))?,
	);

	keeper.receive(
		&mut reading,
		22,
		update(json!({ "kind": "session/slashCommands", "session": "session-1", "slashCommands": [] }))?,
	);

	keeper.receive(
		&mut reading,
		23,
		update(json!({ "kind": "session/usage", "session": "session-1", "usage": { "usedTokens": 5 } }))?,
	);

	let state = state(&reading)?;
	assert_eq!(state.configuration_options, []);
	assert_eq!(state.slash_commands, []);
	assert_eq!(state.usage.used_tokens, Some(5));
	assert_eq!(state.usage.context_window, None);
	assert_eq!(state.usage.cost, None);

	return Ok(());
}

#[test]
fn the_turn_follows_its_updates() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({ "kind": "session/turn", "session": "session-1", "state": "waitingForAnswer" }))?,
	);

	assert_eq!(state(&reading)?.turn.state, TurnState::WaitingForAnswer);

	keeper.receive(
		&mut reading,
		22,
		update(json!({ "kind": "session/turn", "session": "session-1", "state": "idle", "stopReason": "cancelled" }))?,
	);

	assert_eq!(state(&reading)?.turn.state, TurnState::Idle);
	assert_eq!(state(&reading)?.turn.stop_reason, Some(StopReason::Cancelled));

	keeper.receive(
		&mut reading,
		23,
		update(json!({ "kind": "session/turn", "session": "session-1", "state": "running" }))?,
	);

	assert_eq!(state(&reading)?.turn.stop_reason, None, "a new turn has no stop reason");

	return Ok(());
}

#[test]
fn the_details_change_only_the_fields_the_update_gives() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(json!({
			"kind": "session/details",
			"session": "session-1",
			"state": "active",
			"waitingForPerson": true,
			"settlesAfterTurn": true,
			"updatedAt": 1_781_000_009_000_u64
		}))?,
	);

	let details = &state(&reading)?.details;
	assert_eq!(details.state, SessionState::Active);
	assert!(details.waiting_for_person);
	assert!(details.settles_after_turn);
	assert_eq!(details.title.as_deref(), Some("Fix the build"));
	assert_eq!(details.updated_at.0, 1_781_000_009_000);
	assert_eq!(details.created_at.0, 1_781_000_000_000);

	return Ok(());
}

#[test]
fn an_error_is_set_and_then_cleared_with_null() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(
		&mut reading,
		21,
		update(
			json!({ "kind": "session/details", "session": "session-1", "error": { "message": "the agent exited" } }),
		)?,
	);

	assert_eq!(
		state(&reading)?
			.details
			.error
			.as_ref()
			.map(|error| return error.message.as_str()),
		Some("the agent exited")
	);

	let outcome = keeper.receive(
		&mut reading,
		22,
		update(json!({ "kind": "session/details", "session": "session-1", "title": "Again" }))?,
	);

	assert_eq!(outcome, CHANGED);
	assert!(state(&reading)?.details.error.is_some(), "an update that leaves the error out keeps it");

	keeper.receive(
		&mut reading,
		23,
		update(json!({ "kind": "session/details", "session": "session-1", "error": null }))?,
	);

	assert_eq!(state(&reading)?.details.error, None);

	return Ok(());
}

#[test]
fn a_permission_request_waits_until_it_is_answered() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let request = |status: &str| {
		return update(json!({
			"kind": "session/permissionRequest",
			"session": "session-1",
			"request": "request-1",
			"toolCall": "tool-1",
			"title": "Run touch marker.txt",
			"options": [
				{ "identifier": "allow", "name": "Allow", "kind": "allowOnce" },
				{ "identifier": "reject", "name": "Reject", "kind": "rejectOnce" }
			],
			"status": status
		}));
	};

	assert_eq!(keeper.receive(&mut reading, 21, request("pending")?), CHANGED);
	assert_eq!(state(&reading)?.permission_requests.len(), 1);
	assert_eq!(state(&reading)?.permission_requests[0].status, PermissionRequestStatus::Pending);
	assert_eq!(state(&reading)?.permission_requests[0].options.len(), 2);

	assert_eq!(
		keeper.receive(&mut reading, 22, request("pending")?),
		UNCHANGED,
		"the same request again changes nothing"
	);

	assert_eq!(keeper.receive(&mut reading, 23, request("answered")?), CHANGED);
	assert_eq!(state(&reading)?.permission_requests, []);

	assert_eq!(
		keeper.receive(&mut reading, 24, request("answered")?),
		UNCHANGED,
		"an answer for a request that left changes nothing"
	);

	return Ok(());
}

#[test]
fn a_question_waits_until_it_is_cancelled() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let question = |status: &str| {
		return update(json!({
			"kind": "session/question",
			"session": "session-1",
			"question": "question-1",
			"title": "Which colour?",
			"input": { "type": "choice", "multiple": false, "options": [{ "identifier": "0", "label": "Red" }] },
			"status": status
		}));
	};

	keeper.receive(&mut reading, 21, question("pending")?);
	assert_eq!(state(&reading)?.questions.len(), 1);
	assert_eq!(state(&reading)?.questions[0].status, QuestionStatus::Pending);

	keeper.receive(&mut reading, 22, question("cancelled")?);
	assert_eq!(state(&reading)?.questions, []);

	return Ok(());
}

/// An update of the permission request `request-1`, with `extra` on top.
fn permission_request(status: &str, extra: &Value) -> Result<Update, serde_json::Error> {
	let mut request = json!({
		"kind": "session/permissionRequest",
		"session": "session-1",
		"request": "request-1",
		"title": "Run touch marker.txt",
		"options": [
			{ "identifier": "allow", "name": "Allow", "kind": "allowOnce" },
			{ "identifier": "reject", "name": "Reject", "kind": "rejectOnce" }
		],
		"status": status
	});

	if let (Some(request), Some(extra)) = (request.as_object_mut(), extra.as_object()) {
		request.extend(extra.clone());
	}

	return update(request);
}

#[test]
fn an_answered_request_closes_with_the_client_that_answered() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(&mut reading, 21, permission_request("pending", &json!({}))?);
	assert_eq!(reading.closed, []);

	let answered = json!({ "selectedOption": "allow", "answeredBy": { "name": "Phone" } });
	assert_eq!(keeper.receive(&mut reading, 22, permission_request("answered", &answered)?), CHANGED);

	let [Ask::Permission(closed)] = reading.closed.as_slice() else {
		return Err(format!("one closed permission request, not {:?}", reading.closed).into());
	};

	assert_eq!(closed.identifier.as_str(), "request-1");
	assert_eq!(closed.selected_option.as_ref().map(|option| return option.as_str()), Some("allow"));
	assert_eq!(reading.closed[0].key(), AskKey::Permission(PermissionRequestIdentifier::new("request-1")));
	assert!(reading.closed[0].is_answered());
	assert_eq!(
		reading.closed[0]
			.answered_by()
			.and_then(|answerer| return answerer.name.as_deref()),
		Some("Phone")
	);

	return Ok(());
}

#[test]
fn a_cancelled_question_closes_with_its_status_and_no_answerer() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let question = |status: &str| {
		return update(json!({
			"kind": "session/question",
			"session": "session-1",
			"question": "question-1",
			"title": "Which colour?",
			"input": { "type": "choice", "multiple": false, "options": [{ "identifier": "0", "label": "Red" }] },
			"status": status
		}));
	};

	keeper.receive(&mut reading, 21, question("pending")?);
	keeper.receive(&mut reading, 22, question("cancelled")?);

	let [Ask::Question(closed)] = reading.closed.as_slice() else {
		return Err(format!("one closed question, not {:?}", reading.closed).into());
	};

	assert_eq!(closed.status, QuestionStatus::Cancelled);
	assert!(!reading.closed[0].is_answered());
	assert_eq!(reading.closed[0].answered_by(), None);

	return Ok(());
}

#[test]
fn an_answer_for_an_ask_that_did_not_wait_is_ignored() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let answered = json!({ "selectedOption": "allow", "answeredBy": { "name": "Phone" } });

	assert_eq!(keeper.receive(&mut reading, 21, permission_request("answered", &answered)?), UNCHANGED);
	assert_eq!(reading.closed, []);

	return Ok(());
}

#[test]
fn a_snapshot_keeps_the_asks_that_closed() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	keeper.receive(&mut reading, 21, permission_request("pending", &json!({}))?);
	keeper.receive(&mut reading, 22, permission_request("answered", &json!({ "selectedOption": "reject" }))?);
	keeper.receive(&mut reading, 40, snapshot()?);

	assert_eq!(reading.closed.len(), 1);
	assert_eq!(reading.closed[0].key(), AskKey::Permission(PermissionRequestIdentifier::new("request-1")));

	return Ok(());
}

#[test]
fn a_gap_is_not_applied_and_asks_for_the_updates_after_the_last_one() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;
	let before = reading.clone();

	let skipped = update(json!({ "kind": "session/turn", "session": "session-1", "state": "idle" }))?;
	let outcome = keeper.receive(&mut reading, 23, skipped);

	assert_eq!(outcome, GAP);
	assert_eq!(reading, before, "the update is not applied");
	assert_eq!(keeper.sequence(), Some(20), "the host is asked for the updates after 20");

	return Ok(());
}

#[test]
fn an_update_that_arrives_again_changes_nothing() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;
	let before = reading.clone();

	let again = update(json!({ "kind": "session/turn", "session": "session-1", "state": "idle" }))?;

	assert_eq!(keeper.receive(&mut reading, 19, again.clone()), UNCHANGED);
	assert_eq!(keeper.receive(&mut reading, 20, again), UNCHANGED);
	assert_eq!(reading, before);
	assert_eq!(keeper.sequence(), Some(20));

	return Ok(());
}

#[test]
fn an_update_of_a_kind_nobody_knows_counts_in_the_sequence() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let outcome =
		keeper.receive(&mut reading, 21, update(json!({ "kind": "session/hologram", "session": "session-1" }))?);

	assert_eq!(outcome, UNCHANGED);
	assert_eq!(keeper.sequence(), Some(21));

	return Ok(());
}

#[test]
fn updates_wait_for_the_snapshot_and_apply_on_top_of_it() -> TestResult {
	let mut keeper = SessionKeeper::new();
	let mut reading = SessionReading::empty();

	let turn = |state: &str| return update(json!({ "kind": "session/turn", "session": "session-1", "state": state }));

	// The first two are older than the snapshot, so the snapshot already holds
	// what they say. The third follows it.
	assert_eq!(keeper.receive(&mut reading, 19, turn("idle")?), UNCHANGED);
	assert_eq!(keeper.receive(&mut reading, 20, turn("idle")?), UNCHANGED);
	assert_eq!(keeper.receive(&mut reading, 21, turn("waitingForAnswer")?), UNCHANGED);
	assert_eq!(reading.state, None);

	assert_eq!(keeper.receive(&mut reading, 20, snapshot()?), CHANGED);

	assert_eq!(state(&reading)?.turn.state, TurnState::WaitingForAnswer);
	assert_eq!(keeper.sequence(), Some(21));

	return Ok(());
}

#[test]
fn updates_that_waited_and_leave_a_gap_ask_for_the_missing_ones() -> TestResult {
	let mut keeper = SessionKeeper::new();
	let mut reading = SessionReading::empty();

	keeper.receive(
		&mut reading,
		25,
		update(json!({ "kind": "session/turn", "session": "session-1", "state": "idle" }))?,
	);

	let outcome = keeper.receive(&mut reading, 20, snapshot()?);

	assert_eq!(outcome, Outcome { changed: true, gap: true });
	assert_eq!(keeper.sequence(), Some(20));
	assert_eq!(state(&reading)?.turn.state, TurnState::Running);

	return Ok(());
}

#[test]
fn a_restart_keeps_the_state_until_the_new_snapshot() -> TestResult {
	let (mut keeper, mut reading) = live(20)?;

	let outcome = keeper.restart(&mut reading);

	assert_eq!(outcome, CHANGED);
	assert_eq!(reading.status, SessionStatus::Loading);
	assert_eq!(keeper.sequence(), None);
	assert_eq!(state(&reading)?.transcript.len(), 4, "the state stays, so a view can show it as stale");

	// A host that started again counts from the start.
	let mut replacement = value(SNAPSHOT)?;
	replacement["transcript"] = json!([]);

	keeper.receive(&mut reading, 1, update(replacement)?);

	assert_eq!(reading.status, SessionStatus::Ready);
	assert_eq!(state(&reading)?.transcript, []);
	assert_eq!(keeper.sequence(), Some(1));

	return Ok(());
}

#[test]
fn a_failed_session_keeps_its_last_state() -> TestResult {
	let (_, mut reading) = live(20)?;

	let outcome = fail(&mut reading, SubscriptionError::Stopped);

	assert_eq!(outcome, CHANGED);
	assert_eq!(reading.status, SessionStatus::Failed(SubscriptionError::Stopped));
	assert!(reading.state.is_some());

	return Ok(());
}

#[test]
fn the_state_is_a_snapshot_of_the_session() -> TestResult {
	let (_, reading) = live(20)?;

	let recorded: SessionSnapshot = serde_json::from_value(value(SNAPSHOT)?)?;

	assert_eq!(reading.state, Some(recorded));

	return Ok(());
}
