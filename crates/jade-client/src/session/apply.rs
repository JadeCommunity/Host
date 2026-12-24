//! What each update of a session does to its state (D-0040).

use super::Ask;
use jade_protocol::ContentBlock;
use jade_protocol::Diff;
use jade_protocol::DiffUpdate;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageUpdate;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::Plan;
use jade_protocol::Question;
use jade_protocol::QuestionStatus;
use jade_protocol::QuestionUpdate;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionSnapshot;
use jade_protocol::ToolCall;
use jade_protocol::ToolCallCategory;
use jade_protocol::ToolCallIdentifier;
use jade_protocol::ToolCallStatus;
use jade_protocol::ToolCallUpdate;
use jade_protocol::TranscriptEntry;
use jade_protocol::TranscriptMessage;
use jade_protocol::Turn;
use jade_protocol::TurnTimes;
use jade_protocol::Update;

/// Applies one update of a session to its state, and returns whether the
/// state changed. A permission request or a question that stops waiting
/// leaves the state for `closed`.
///
/// A snapshot is not handled here, because it replaces the state and sets the
/// sequence number, which the keeper owns. An update of a kind that this
/// version does not know, or one that is not about a session, changes
/// nothing.
pub fn apply(state: &mut SessionSnapshot, closed: &mut Vec<Ask>, update: Update) -> bool {
	return match update {
		Update::SessionDetails(details) => apply_details(&mut state.details, details),
		Update::SessionMessage(message) => upsert_message(&mut state.transcript, message),
		Update::SessionMessageChunk(chunk) => append_chunk(&mut state.transcript, chunk),
		Update::SessionToolCall(tool_call) => upsert_tool_call(&mut state.transcript, tool_call),
		Update::SessionDiff(diff) => upsert_diff(&mut state.transcript, diff),
		Update::SessionPlan(plan) => replace(&mut state.plan, Plan { entries: plan.entries }),
		Update::SessionConfigurationOptions(options) => {
			replace(&mut state.configuration_options, options.configuration_options)
		}
		Update::SessionSlashCommands(commands) => replace(&mut state.slash_commands, commands.slash_commands),
		Update::SessionUsage(usage) => replace(&mut state.usage, usage.usage),
		Update::SessionTurn(turn) => {
			let times_changed = turn
				.times
				.is_some_and(|times| return upsert_turn_times(&mut state.turn_times, times));

			replace(&mut state.turn, Turn { state: turn.state, stop_reason: turn.stop_reason }) | times_changed
		}
		Update::SessionPermissionRequest(request) => {
			apply_permission_request(&mut state.permission_requests, closed, request)
		}
		Update::SessionQuestion(question) => apply_question(&mut state.questions, closed, question),
		Update::SessionSnapshot(_)
		| Update::IndexSession(_)
		| Update::IndexSessionRemoved(_)
		| Update::IndexSnapshot(_)
		| Update::Agent(_)
		| Update::AgentsSnapshot(_)
		| Update::Project(_)
		| Update::ProjectRemoved(_)
		| Update::ProjectsSnapshot(_)
		| Update::SettingsPlugin(_)
		| Update::SettingsSnapshot(_)
		| Update::Unknown(_) => false,
	};
}

/// Sets `slot` to `value`, and tells whether that changed it.
fn replace<T>(slot: &mut T, value: T) -> bool
where
	T: PartialEq,
{
	if *slot == value {
		return false;
	}

	*slot = value;

	return true;
}

/// Sets `slot` to `value` when there is one. A field left out stays as it was.
fn replace_given<T>(slot: &mut T, value: Option<T>) -> bool
where
	T: PartialEq,
{
	return value.is_some_and(|value| return replace(slot, value));
}

fn apply_details(details: &mut Session, update: SessionDetailsUpdate) -> bool {
	let mut changed = false;

	if let Some(agent_session) = update.agent_session {
		changed |= replace(&mut details.agent_session, Some(agent_session));
	}

	if let Some(title) = update.title {
		changed |= replace(&mut details.title, Some(title));
	}

	changed |= replace_given(&mut details.state, update.state);
	changed |= replace_given(&mut details.waiting_for_person, update.waiting_for_person);
	changed |= replace_given(&mut details.settles_after_turn, update.settles_after_turn);

	// `null` clears the error, which is a value of its own.
	changed |= replace_given(&mut details.error, update.error);
	changed |= replace_given(&mut details.updated_at, update.updated_at);
	changed |= replace_given(&mut details.lines_added, update.lines_added);
	changed |= replace_given(&mut details.lines_removed, update.lines_removed);

	return changed;
}

/// The message with this identifier. A message that streams is at the end of
/// the transcript, so the search starts there.
fn find_message<'a>(
	transcript: &'a mut [TranscriptEntry],
	identifier: &MessageIdentifier,
) -> Option<&'a mut TranscriptMessage> {
	return transcript.iter_mut().rev().find_map(|entry| {
		return match entry {
			TranscriptEntry::Message(message) if message.identifier == *identifier => Some(message),
			_ => None,
		};
	});
}

fn find_tool_call<'a>(
	transcript: &'a mut [TranscriptEntry],
	identifier: &ToolCallIdentifier,
) -> Option<&'a mut ToolCall> {
	return transcript.iter_mut().rev().find_map(|entry| {
		return match entry {
			TranscriptEntry::ToolCall(tool_call) if tool_call.identifier == *identifier => Some(tool_call),
			_ => None,
		};
	});
}

fn upsert_message(transcript: &mut Vec<TranscriptEntry>, update: MessageUpdate) -> bool {
	let MessageUpdate { message, role, content, .. } = update;

	let Some(held) = find_message(transcript, &message) else {
		transcript.push(TranscriptEntry::Message(TranscriptMessage {
			identifier: message,
			role,
			content: content.unwrap_or_default(),
		}));

		return true;
	};

	let role_changed = replace(&mut held.role, role);

	return replace_given(&mut held.content, content) | role_changed;
}

fn append_chunk(transcript: &mut Vec<TranscriptEntry>, chunk: MessageChunk) -> bool {
	let MessageChunk { message, role, content, .. } = chunk;

	let Some(held) = find_message(transcript, &message) else {
		transcript.push(TranscriptEntry::Message(TranscriptMessage {
			identifier: message,
			role,
			content: vec![content],
		}));

		return true;
	};

	append_block(&mut held.content, content);

	return true;
}

/// Adds the block at the end of the content. Text after text, and thinking
/// after thinking, go into the last block.
fn append_block(blocks: &mut Vec<ContentBlock>, block: ContentBlock) {
	match (blocks.last_mut(), block) {
		(Some(ContentBlock::Text(last)), ContentBlock::Text(next))
		| (Some(ContentBlock::Thinking(last)), ContentBlock::Thinking(next)) => last.text.push_str(&next.text),
		(_, block) => blocks.push(block),
	}
}

fn upsert_tool_call(transcript: &mut Vec<TranscriptEntry>, update: ToolCallUpdate) -> bool {
	let ToolCallUpdate { tool_call, title, category, status, content, locations, .. } = update;

	let Some(held) = find_tool_call(transcript, &tool_call) else {
		transcript.push(TranscriptEntry::ToolCall(ToolCall {
			identifier: tool_call,
			title: title.unwrap_or_default(),
			category: category.unwrap_or(ToolCallCategory::Other),
			status: status.unwrap_or(ToolCallStatus::Pending),
			content: content.unwrap_or_default(),
			locations: locations.unwrap_or_default(),
		}));

		return true;
	};

	let mut changed = replace_given(&mut held.title, title);
	changed |= replace_given(&mut held.category, category);
	changed |= replace_given(&mut held.status, status);
	changed |= replace_given(&mut held.content, content);
	changed |= replace_given(&mut held.locations, locations);

	return changed;
}

fn upsert_diff(transcript: &mut Vec<TranscriptEntry>, update: DiffUpdate) -> bool {
	let diff = Diff {
		identifier: update.diff,
		tool_call: update.tool_call,
		path: update.path,
		old_text: update.old_text,
		new_text: update.new_text,
	};

	let held = transcript.iter_mut().rev().find_map(|entry| {
		return match entry {
			TranscriptEntry::Diff(held) if held.identifier == diff.identifier => Some(held),
			_ => None,
		};
	});

	let Some(held) = held else {
		transcript.push(TranscriptEntry::Diff(diff));

		return true;
	};

	return replace(held, diff);
}

/// Replaces the times of the turn that `times.prompt` started, or adds them
/// for a turn that starts.
fn upsert_turn_times(list: &mut Vec<TurnTimes>, times: TurnTimes) -> bool {
	let held = list.iter_mut().rev().find(|held| return held.prompt == times.prompt);

	let Some(held) = held else {
		list.push(times);

		return true;
	};

	return replace(held, times);
}

/// A request that waits for an answer stays in the list. One that was
/// answered or cancelled leaves it for `closed`, because the state holds only
/// the requests that wait (D-0040). A request that closes without having
/// waited in the list is one the snapshot already left out, and changes
/// nothing.
fn apply_permission_request(
	requests: &mut Vec<PermissionRequest>,
	closed: &mut Vec<Ask>,
	update: PermissionRequestUpdate,
) -> bool {
	let request = PermissionRequest {
		identifier: update.request,
		tool_call: update.tool_call,
		title: update.title,
		options: update.options,
		status: update.status,
		selected_option: update.selected_option,
		answered_by: update.answered_by,
	};

	let finished = matches!(request.status, PermissionRequestStatus::Answered | PermissionRequestStatus::Cancelled);
	let position = requests.iter().position(|held| return held.identifier == request.identifier);

	return match (position, finished) {
		(Some(position), true) => {
			requests.remove(position);
			closed.push(Ask::Permission(request));

			true
		}
		(Some(position), false) => replace(&mut requests[position], request),
		(None, true) => false,
		(None, false) => {
			requests.push(request);

			true
		}
	};
}

/// Like [`apply_permission_request`], for the questions of the agent.
fn apply_question(questions: &mut Vec<Question>, closed: &mut Vec<Ask>, update: QuestionUpdate) -> bool {
	let question = Question {
		identifier: update.question,
		title: update.title,
		detail: update.detail,
		input: update.input,
		status: update.status,
		answer: update.answer,
		answered_by: update.answered_by,
	};

	let finished = matches!(question.status, QuestionStatus::Answered | QuestionStatus::Cancelled);
	let position = questions.iter().position(|held| return held.identifier == question.identifier);

	return match (position, finished) {
		(Some(position), true) => {
			questions.remove(position);
			closed.push(Ask::Question(question));

			true
		}
		(Some(position), false) => replace(&mut questions[position], question),
		(None, true) => false,
		(None, false) => {
			questions.push(question);

			true
		}
	};
}
