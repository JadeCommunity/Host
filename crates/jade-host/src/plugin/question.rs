//! How the host asks a plugin something that the plugin answers later, once its programs
//! ended (T-0242).
//!
//! The instance that got a question keeps who waits for it, so nobody waits for an instance
//! that is gone.

use super::bindings::changes::exports::jade::host::change_events::FileRequest;
use super::bindings::changes::exports::jade::host::change_events::Look;
use super::bindings::worktrees::exports::jade::host::worktree_events::CheckRequest;
use super::bindings::worktrees::exports::jade::host::worktree_events::ListRequest;
use super::error::CallError;
use jade_protocol::ChangedContent;
use std::collections::HashMap;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::oneshot;

/// A question for a plugin.
pub(super) enum Question {
	Look(Look),
	File(FileRequest),
	Repositories(ListRequest),
	Worktree(CheckRequest),
}

impl Question {
	pub(super) const fn number(&self) -> u32 {
		return match self {
			Self::Look(look) => look.number,
			Self::File(request) => request.number,
			Self::Repositories(request) => request.number,
			Self::Worktree(request) => request.number,
		};
	}

	/// The function of the plugin that gets it, for the log.
	pub(super) const fn function(&self) -> &'static str {
		return match self {
			Self::Look(_) => "change-events.on-look",
			Self::File(_) => "change-events.on-file",
			Self::Repositories(_) => "worktree-events.on-list",
			Self::Worktree(_) => "worktree-events.on-check",
		};
	}
}

/// What a plugin says to a question.
pub(super) enum Answer {
	Look(String),
	File(ChangedContent),
	Repositories(String),
	Worktree(String),
	Failed(String),
}

/// Why a plugin gave no answer. The text is for the person.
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

	/// Says to whoever waits for the question `number` that no answer comes.
	pub(super) fn close(&mut self, number: u32) {
		self.waiting.remove(&number);
	}

	/// Gives `answer` to whoever waits for it.
	pub(super) fn answer(&mut self, number: u32, answer: Answer) {
		if let Some(waiting) = self.waiting.remove(&number) {
			let _ = waiting.send(answer);
		}
	}
}
