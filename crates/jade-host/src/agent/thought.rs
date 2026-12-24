//! The time that an agent took for a thought (T-0181). A provider can give the
//! whole text of a thought at once, so a client that counts by itself gets it
//! wrong, and loses it when the session is opened again. The host puts the times
//! in the updates before it publishes and stores them.

use jade_protocol::ContentBlock;
use jade_protocol::MessageChunk;
use jade_protocol::ThinkingContent;
use jade_protocol::Timestamp;

/// Gives a piece of a thought its times: every piece says when it came, and the
/// first one also when the thought started, unless the driver said it.
/// `held` is the content that the message has before the piece.
pub(super) fn time_piece(held: &[ContentBlock], chunk: &mut MessageChunk, now: Timestamp) {
	let ContentBlock::Thinking(piece) = &mut chunk.content else {
		return;
	};

	let goes_on = matches!(held.last(), Some(ContentBlock::Thinking(_)));

	piece.started_at = (!goes_on).then(|| return piece.started_at.unwrap_or(now));
	piece.ended_at.get_or_insert(now);
}

/// Gives the thoughts of a message that comes whole the times of those in
/// `held`, which its pieces built. A driver repeats the whole content at the end
/// of a message, and knows nothing of the times.
pub(super) fn keep_times(held: &[ContentBlock], content: &mut [ContentBlock]) {
	let timed = held.iter().filter_map(|block| {
		return match block {
			ContentBlock::Thinking(thought) => Some(thought),
			_ => None,
		};
	});

	let replaced = content.iter_mut().filter_map(|block| {
		return match block {
			ContentBlock::Thinking(thought) => Some(thought),
			_ => None,
		};
	});

	for (thought, timed) in replaced.zip(timed) {
		let ThinkingContent { started_at, ended_at, .. } = timed;

		thought.started_at = thought.started_at.or(*started_at);
		thought.ended_at = thought.ended_at.or(*ended_at);
	}
}

#[cfg(test)]
mod tests {
	use super::keep_times;
	use super::time_piece;
	use jade_protocol::ContentBlock;
	use jade_protocol::MessageChunk;
	use jade_protocol::MessageIdentifier;
	use jade_protocol::MessageRole;
	use jade_protocol::SessionIdentifier;
	use jade_protocol::TextContent;
	use jade_protocol::ThinkingContent;
	use jade_protocol::Timestamp;

	fn thought(text: &str, times: Option<(u64, u64)>) -> ContentBlock {
		return ContentBlock::Thinking(ThinkingContent {
			text: text.to_owned(),
			started_at: times.map(|(started_at, _)| return Timestamp(started_at)),
			ended_at: times.map(|(_, ended_at)| return Timestamp(ended_at)),
		});
	}

	fn text(text: &str) -> ContentBlock {
		return ContentBlock::Text(TextContent::new(text));
	}

	/// The content of a message after `pieces`, each at its time.
	fn stream(pieces: impl IntoIterator<Item = (u64, ContentBlock)>) -> Vec<ContentBlock> {
		let mut content = Vec::new();

		for (now, piece) in pieces {
			let mut chunk = MessageChunk {
				session: SessionIdentifier::new("session"),
				message: MessageIdentifier::new("message"),
				role: MessageRole::Assistant,
				content: piece,
			};

			time_piece(&content, &mut chunk, Timestamp(now));
			chunk.content.append_to(&mut content);
		}

		return content;
	}

	#[test]
	fn a_thought_lasts_from_its_first_piece_to_its_last() {
		let content = stream([
			(10, thought("Let me ", None)),
			(14, thought("see", None)),
			(20, text("Yes")),
			(30, thought("Or not", None)),
		]);

		assert_eq!(content, [thought("Let me see", Some((10, 14))), text("Yes"), thought("Or not", Some((30, 30)))]);
	}

	#[test]
	fn a_thought_starts_when_the_driver_says_so() {
		let started = ContentBlock::Thinking(ThinkingContent {
			text: "Let me ".to_owned(),
			started_at: Some(Timestamp(3)),
			ended_at: None,
		});

		let content = stream([(10, started), (10, thought("see", None))]);

		assert_eq!(content, [thought("Let me see", Some((3, 10)))]);
	}

	#[test]
	fn a_message_that_comes_whole_keeps_the_times_of_its_thoughts() {
		let held = [thought("One", Some((10, 14))), text("Yes"), thought("Two", Some((30, 36)))];
		let mut content = [thought("One.", None), thought("Two.", None), text("Yes."), thought("Three.", None)];

		keep_times(&held, &mut content);

		let expected =
			[thought("One.", Some((10, 14))), thought("Two.", Some((30, 36))), text("Yes."), thought("Three.", None)];

		assert_eq!(content, expected);
	}
}
