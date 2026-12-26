use super::error::StoreError;
use super::writes::Statements;
use super::writes::number;
use super::writes::text;
use jade_protocol::ContentBlock;
use jade_protocol::ImageIdentifier;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptQueue;
use jade_protocol::QueuedPrompt;
use jade_protocol::SessionIdentifier;
use rusqlite::Connection;
use rusqlite::types::Value;
use std::collections::BTreeSet;

/// The prompts that wait in the queue of each session (T-0021), apart from the
/// transcripts, because a prompt is in one or the other. `content` holds the
/// JSON of its blocks, and the images that they name are in `images`.
///
/// Nothing says whether a queue is paused. Every queue is, when the host starts
/// (D-0042).
pub(super) const QUEUE_SCHEMA: &str = "
CREATE TABLE queued_prompts (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	message TEXT NOT NULL,
	position INTEGER NOT NULL,
	content TEXT NOT NULL,
	PRIMARY KEY (session, message)
) STRICT;
";

/// Who wrote the blocks of a prompt when no person did, as the JSON of a list of
/// `MessageSender` (T-0200).
pub(super) const SENDERS_MIGRATION: &str = "ALTER TABLE queued_prompts ADD COLUMN senders TEXT NOT NULL DEFAULT '[]';";

/// The position of a row whose prompt may have left the queue, while a write
/// goes over the prompts that wait.
const NOT_WAITING: i64 = -1;

/// The queue of a session, for a write that makes the store hold the same.
#[derive(Debug)]
pub struct SavedQueue<'a> {
	pub queue: &'a PromptQueue,

	/// The prompts whose content the store does not have as it is.
	pub changed: &'a BTreeSet<MessageIdentifier>,

	/// The images of prompts that the person removed.
	pub dropped_images: &'a BTreeSet<ImageIdentifier>,
}

impl SavedQueue<'_> {
	pub(super) fn write(&self, statements: &mut Statements, session: &SessionIdentifier) -> Result<(), StoreError> {
		let row = || return text(session.as_str());

		statements.add(
			"UPDATE queued_prompts SET position = ?2 WHERE session = ?1",
			1,
			[row(), Value::Integer(NOT_WAITING)],
		);

		for (position, prompt) in self.queue.prompts.iter().enumerate() {
			let message = text(prompt.message.as_str());

			if self.changed.contains(&prompt.message) {
				statements.add(
					"INSERT OR REPLACE INTO queued_prompts (session, message, position, content, senders)
					VALUES (?1, ?2, ?3, ?4, ?5)",
					2,
					[
						row(),
						message,
						number(position),
						text(serde_json::to_string(&prompt.content)?),
						text(serde_json::to_string(&prompt.senders)?),
					],
				);

				continue;
			}

			statements.add(
				"UPDATE queued_prompts SET position = ?3 WHERE session = ?1 AND message = ?2",
				2,
				[row(), message, number(position)],
			);
		}

		statements.add(
			"DELETE FROM queued_prompts WHERE session = ?1 AND position = ?2",
			1,
			[row(), Value::Integer(NOT_WAITING)],
		);

		for image in self.dropped_images {
			statements.add(
				"DELETE FROM images WHERE session = ?1 AND identifier = ?2",
				2,
				[row(), text(image.as_str())],
			);
		}

		return Ok(());
	}
}

/// A prompt that waits, before its JSON is read.
pub(super) struct PromptRow {
	message: String,
	content: String,
	senders: String,
}

/// The prompts that wait in `session`, in the order they run.
pub(super) fn read_queue(connection: &Connection, session: &SessionIdentifier) -> Result<Vec<PromptRow>, StoreError> {
	let rows = connection
		.prepare_cached("SELECT message, content, senders FROM queued_prompts WHERE session = ?1 ORDER BY position")?
		.query_map([session.as_str()], |row| {
			return Ok(PromptRow { message: row.get(0)?, content: row.get(1)?, senders: row.get(2)? });
		})?
		.collect::<Result<_, _>>()?;

	return Ok(rows);
}

/// The prompt that a row of [`read_queue`] holds.
pub(super) fn decode_prompt(row: PromptRow) -> Result<QueuedPrompt, StoreError> {
	return Ok(QueuedPrompt {
		message: MessageIdentifier(row.message),
		content: serde_json::from_str(&row.content)?,
		senders: serde_json::from_str(&row.senders)?,
	});
}

/// The images that the prompts of `queue` name.
pub(super) fn images_of(queue: &PromptQueue) -> BTreeSet<ImageIdentifier> {
	return queue
		.prompts
		.iter()
		.flat_map(|prompt| return &prompt.content)
		.filter_map(|block| {
			return match block {
				ContentBlock::Image(image) => Some(image.image.clone()),
				_ => None,
			};
		})
		.collect();
}
