//! What another session gets to read of one (T-0200): its state, its last messages
//! and the last text of a turn. Tool calls and thoughts stay out, because they
//! would fill the context of the one that reads.

use super::RecordState;
use super::SessionRecord;
use crate::session_store::Ask;
use crate::session_store::SessionContent;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::ReadMessage;
use jade_protocol::StartedSession;
use jade_protocol::TranscriptEntry;
use jade_protocol::TranscriptMessage;
use jade_protocol::TurnState;
use std::fmt::Write;

/// The most that one call reads, in bytes, which is about 64000 tokens.
const MAXIMUM_READ_LENGTH: usize = 256 * 1024;

impl SessionRecord {
	/// The session as its parent sees it in its list.
	pub(in crate::agent) fn for_parent(&self) -> StartedSession {
		let waits_for_sessions = u64::try_from(self.count_awaited()).unwrap_or(u64::MAX);

		return StartedSession { waits_for_sessions, ..self.lock().for_parent() };
	}

	/// What the person has to answer first, when the session waits for them.
	pub(in crate::agent) fn pending_request(&self) -> Option<String> {
		return self.lock().cache.content().requests().pending().next().map(describe_ask);
	}

	/// The last `count` messages with a text, oldest first. When they are too long
	/// together, the older ones are left out, and the newest one is cut.
	pub(in crate::agent) fn last_messages(&self, count: usize) -> Vec<ReadMessage> {
		return last_messages(self.lock().cache.content(), count);
	}
}

impl RecordState {
	fn for_parent(&mut self) -> StartedSession {
		let unread = self.cache.load().err();
		let details = self.cache.details().clone();
		let content = self.cache.content();
		let turn = content.turn();
		let runs = turn.state != TurnState::Idle;

		let since = content
			.extras()
			.turn_times
			.last()
			.and_then(|times| return times.ended_at.or_else(|| return runs.then_some(times.started_at)));

		return StartedSession {
			session: details.identifier,
			title: details.title.unwrap_or_default(),
			state: details.state,
			since,
			waits_for_person: content.requests().pending().next().map(|ask| return ask.title().to_owned()),
			stop_reason: turn.stop_reason.clone(),
			error: details
				.error
				.map(|error| return error.message)
				.or_else(|| return unread.map(|error| return error.to_string())),
			queued: u64::try_from(content.queue().prompts.len()).unwrap_or(u64::MAX),
			cost: content.extras().usage.cost.clone(),
			waits_for_sessions: 0,
			paused: content.queue().paused.clone(),
		};
	}
}

fn describe_ask(ask: &Ask) -> String {
	return ask
		.detail()
		.map_or_else(|| return ask.title().to_owned(), |detail| return format!("{}\n\n{detail}", ask.title()));
}

fn last_messages(content: &SessionContent, count: usize) -> Vec<ReadMessage> {
	let mut room = MAXIMUM_READ_LENGTH;
	let mut read = Vec::new();

	for message in messages(content.transcript()).rev() {
		if read.len() == count {
			break;
		}

		let Some(mut text) = text_of(message) else {
			continue;
		};

		if text.len() > room && !read.is_empty() {
			break;
		}

		let missing = shorten(&mut text, room);
		room = room.saturating_sub(text.len());

		if missing > 0 {
			// Writing to a string never fails.
			let _ = write!(text, "\n\n[{missing} characters are missing here.]");
		}

		read.push(ReadMessage { role: message.role.clone(), text });
	}

	read.reverse();

	return read;
}

/// The last text that the agent wrote in the turn of `prompt`, cut to `length`
/// bytes, and how many characters are missing then.
pub(super) fn last_text_of_turn(
	content: &SessionContent,
	prompt: &MessageIdentifier,
	length: usize,
) -> Option<(String, usize)> {
	let mut text = messages(content.entries_from(prompt))
		.skip(1)
		.take_while(|message| return message.role != MessageRole::User)
		.filter_map(text_of)
		.last()?;

	let missing = shorten(&mut text, length);

	return Some((text, missing));
}

/// Cuts `text` to `length` bytes, and returns how many characters are missing.
fn shorten(text: &mut String, length: usize) -> usize {
	let end = text.floor_char_boundary(length);
	let missing = text[end..].chars().count();

	text.truncate(end);

	return missing;
}

pub(super) fn messages(entries: &[TranscriptEntry]) -> impl DoubleEndedIterator<Item = &TranscriptMessage> {
	return entries.iter().filter_map(|entry| {
		return match entry {
			TranscriptEntry::Message(message) => Some(message),
			_ => None,
		};
	});
}

/// The texts of a message, or nothing when it has none, as one that is only a
/// thought.
fn text_of(message: &TranscriptMessage) -> Option<String> {
	let texts: Vec<&str> = message
		.content
		.iter()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) if !text.text.trim().is_empty() => Some(text.text.as_str()),
				_ => None,
			};
		})
		.collect();

	return (!texts.is_empty()).then(|| return texts.join("\n\n"));
}
