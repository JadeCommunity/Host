//! What the host asks a plugin about the changes of a session, and how the answer
//! comes back (T-0242).
//!
//! A plugin answers in a later call, once its programs ended. The instance that got a
//! question keeps who waits for it, so nobody waits for an instance that is gone.

use super::bindings::changes::exports::jade::host::change_events::FileRequest;
use super::bindings::changes::exports::jade::host::change_events::Look;
use super::error::CallError;
use jade_protocol::ChangedContent;
use jade_protocol::ChangedFiles;
use jade_protocol::ChangesAnswer;
use std::collections::HashMap;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::oneshot;

/// The longest answer about what changed, in bytes.
const ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// How many repositories an answer has at most, and how many files each of its lists.
const REPOSITORIES: usize = 100;
const FILES: usize = 1000;

/// The longest change of one file that a client gets, in bytes.
pub(super) const PATCH_BYTES: usize = 4 * 1024 * 1024;

/// A question for the plugin of a view.
pub(super) enum Question {
	Look(Look),
	File(FileRequest),
}

impl Question {
	pub(super) const fn number(&self) -> u32 {
		return match self {
			Self::Look(look) => look.number,
			Self::File(request) => request.number,
		};
	}

	/// The function of the plugin that gets it, for the log.
	pub(super) const fn function(&self) -> &'static str {
		return match self {
			Self::Look(_) => "change-events.on-look",
			Self::File(_) => "change-events.on-file",
		};
	}
}

/// What a plugin says to a question.
pub(super) enum Answer {
	Look(String),
	File(ChangedContent),
	Failed(String),
}

/// Why the plugin of a view gave no answer. The text is for the person.
#[derive(Debug, Error)]
pub enum AskError {
	#[error(transparent)]
	Call(#[from] CallError),

	/// The plugin said that it has none.
	#[error("{0}")]
	Failed(String),

	/// The instance that got the question is gone, as after a call that passed a limit.
	#[error("the plugin stopped before it answered")]
	Lost,

	#[error("the plugin did not answer within {} seconds", .0.as_secs_f64())]
	TimedOut(Duration),

	/// The plugin answered something else, or an answer that the host refuses.
	#[error("the answer of the plugin is not valid: {0}")]
	Invalid(String),
}

/// Who waits for the answers of one instance of a plugin.
#[derive(Default)]
pub(super) struct OpenQuestions {
	waiting: HashMap<u32, oneshot::Sender<Answer>>,
}

impl OpenQuestions {
	/// Waits for the answer to the question `number`.
	pub(super) fn open(&mut self, number: u32) -> oneshot::Receiver<Answer> {
		let (sender, receiver) = oneshot::channel();

		// Nobody waits any more for those that took too long.
		self.waiting.retain(|_, waiting| return !waiting.is_closed());
		self.waiting.insert(number, sender);

		return receiver;
	}

	/// Gives `answer` to whoever waits for it.
	pub(super) fn answer(&mut self, number: u32, answer: Answer) {
		if let Some(waiting) = self.waiting.remove(&number) {
			let _ = waiting.send(answer);
		}
	}
}

/// Reads the answer about what changed, within the bounds of the host.
pub(super) fn read_answer(text: &str) -> Result<ChangesAnswer, AskError> {
	if text.len() > ANSWER_BYTES {
		return Err(AskError::Invalid(format!("it has more than {ANSWER_BYTES} bytes")));
	}

	let mut answer: ChangesAnswer =
		serde_json::from_str(text).map_err(|error| return AskError::Invalid(error.to_string()))?;

	answer.repositories.truncate(REPOSITORIES);

	for repository in &mut answer.repositories {
		cut(&mut repository.edited);

		if let Some(others) = &mut repository.others {
			cut(others);
		}
	}

	return Ok(answer);
}

fn cut(files: &mut ChangedFiles) {
	files.files.truncate(FILES);
	files.files.shrink_to_fit();
}
