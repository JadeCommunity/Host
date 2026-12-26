use crate::ContentBlock;
use crate::MessageIdentifier;
use crate::MessageSender;
use crate::MessageUpdate;
use crate::SenderPurpose;
use crate::SessionIdentifier;
use crate::Update;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The most prompts that wait in the queue of a session (T-0021). Those of the
/// person and those of other sessions (T-0200) have as many places each, so that
/// no agent takes the ones of the person.
pub const MAXIMUM_QUEUED_PROMPTS: usize = 20;

open_enum! {
	/// Why a queue waits for the person, who goes on with `queue/continue`.
	pub enum QueuePause {
		/// The turn before did not finish: the person cancelled it, it reached a
		/// limit, it failed, or the agent refused or exited. The next prompt was
		/// written for a state that did not come. The stop reason of the turn and
		/// the error of the session say more.
		TurnNotFinished = "turnNotFinished",

		/// The host stopped while prompts waited (D-0042).
		HostStopped = "hostStopped",

		/// The next prompt has an image that the model of the session does not
		/// take, as after a change of the model.
		ImagesNotTaken = "imagesNotTaken",

		/// The host could not read the next prompt from its database. The error of
		/// the session says why.
		NotReadable = "notReadable",

		/// Other sessions woke the agent as many times in a row as the setting
		/// `sessions.wakes_in_a_row` lets, without a word of the person (T-0200). So
		/// two sessions that answer each other stop. What they wrote waits, and
		/// `PromptQueue.wakes` says how many times it was.
		WokenTooOften = "wokenTooOften",
	}
}

/// A prompt that waits in the queue of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueuedPrompt {
	/// The message that the prompt becomes in the transcript when its turn
	/// starts. It names the prompt in the queue until then.
	pub message: MessageIdentifier,

	/// The blocks of the prompt, as its message will have them. An image is only
	/// named, and `session/read_image` gives its bytes.
	pub content: Vec<ContentBlock>,

	/// The sessions that wrote the blocks, as in `TranscriptMessage`, when no
	/// person did (T-0200).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub senders: Vec<MessageSender>,
}

/// The prompts of a session that wait for its turn to end (D-0041, T-0021).
///
/// The host sends the first one when a turn finishes. A paused queue sends
/// nothing by itself, also when a later turn finishes.
///
/// A new prompt of the person goes after their others and before those that other
/// sessions wrote (T-0200), and any other prompt goes to the end.
///
/// The reports of the sessions that this one started wait here too (T-0200).
/// They go after the prompts, all together as one message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromptQueue {
	/// The prompts, in the order they run.
	pub prompts: Vec<QueuedPrompt>,

	/// The started sessions whose reports wait, each one once. They have a room of
	/// their own beside the prompts.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub reports: Vec<SessionIdentifier>,

	/// Why the queue waits for the person. Absent, it goes on by itself. An empty
	/// queue is paused only while a report of a session that this one started is to
	/// come, which then waits too. The next prompt of the person ends such a pause,
	/// and one that holds back what other sessions wrote alone.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub paused: Option<QueuePause>,

	/// How many times in a row other sessions woke the agent, with the pause
	/// `wokenTooOften` only. A prompt of the person and `queue/continue` count from
	/// zero again.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub wakes: Option<u64>,
}

impl PromptQueue {
	/// Whether nothing waits, neither a prompt nor a report.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		return self.prompts.is_empty() && self.reports.is_empty();
	}

	/// Whether the queue is as that of a new session: nothing waits, and nothing
	/// would.
	#[must_use]
	pub const fn is_default(&self) -> bool {
		return self.is_empty() && self.paused.is_none();
	}

	/// The place of the prompt `message` in the queue, from 0.
	#[must_use]
	pub fn position(&self, message: &MessageIdentifier) -> Option<usize> {
		return self.prompts.iter().position(|prompt| return prompt.message == *message);
	}

	/// Applies an update of the session to its queue, and tells whether that
	/// changed the queue. The host and a client both do it with this.
	///
	/// Three kinds change it. `session/queuedPrompt` adds a prompt or replaces its
	/// content, and `session/queue` gives the order, the reports and the pause. A
	/// `session/message` with the identifier of a prompt takes it out, because it is
	/// in the transcript from then on, and one with reports takes those out. The
	/// pause ends when it leaves nothing.
	pub fn apply(&mut self, update: &Update) -> bool {
		return match update {
			Update::SessionQueuedPrompt(update) => self.put(update),
			Update::SessionQueue(update) => self.arrange(update),
			Update::SessionMessage(update) => self.take(update),
			_ => false,
		};
	}

	/// Takes out what the agent gets with a message.
	fn take(&mut self, update: &MessageUpdate) -> bool {
		let before = self.prompts.len() + self.reports.len();

		self.prompts.retain(|prompt| return prompt.message != update.message);

		self.reports.retain(|session| {
			return !update
				.senders
				.iter()
				.any(|sender| return sender.purpose == SenderPurpose::Report && sender.session == *session);
		});

		let changed = self.prompts.len() + self.reports.len() < before;

		if changed && self.is_empty() {
			self.paused = None;
			self.wakes = None;
		}

		return changed;
	}

	fn put(&mut self, update: &QueuedPromptUpdate) -> bool {
		let QueuedPromptUpdate { message, content, senders, .. } = update;

		let Some(position) = self.position(message) else {
			self.prompts.push(QueuedPrompt {
				message: message.clone(),
				content: content.clone(),
				senders: senders.clone(),
			});

			return true;
		};

		let held = &mut self.prompts[position].content;
		let changed = held != content;
		held.clone_from(content);

		return changed;
	}

	fn arrange(&mut self, update: &QueueUpdate) -> bool {
		let mut before = std::mem::take(&mut self.prompts);
		let count = before.len();
		let mut moved = false;

		for message in &update.prompts {
			let Some(position) = before.iter().position(|prompt| return prompt.message == *message) else {
				continue;
			};

			moved |= position > 0;
			self.prompts.push(before.remove(position));
		}

		let changed =
			moved || self.prompts.len() < count || self.reports != update.reports || self.paused != update.paused;

		self.reports.clone_from(&update.reports);
		self.paused.clone_from(&update.paused);
		self.wakes = update.wakes;

		return changed;
	}
}

/// The update of kind `session/queuedPrompt`: a prompt joined the end of the
/// queue, or the content of one changed. It carries that prompt alone.
///
/// When the prompt runs, a `session/message` with the same identifier adds it to
/// the transcript, and that update takes it out of the queue. No other update
/// says so, so a client never shows the prompt twice or not at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueuedPromptUpdate {
	pub session: SessionIdentifier,

	/// The prompt that the update adds or changes.
	pub message: MessageIdentifier,

	/// The whole content of the prompt.
	pub content: Vec<ContentBlock>,

	/// Who wrote a new prompt, as in `QueuedPrompt`. Those of a prompt do not
	/// change.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub senders: Vec<MessageSender>,
}

/// The update of kind `session/queue`: a prompt was removed, the order changed,
/// a report waits, or the queue paused or goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueUpdate {
	pub session: SessionIdentifier,

	/// Every prompt that waits, in the order they run. A prompt that is not here
	/// left the queue, and nobody sent it.
	pub prompts: Vec<MessageIdentifier>,

	/// Every started session whose report waits.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub reports: Vec<SessionIdentifier>,

	/// Why the queue waits for the person. Absent, it goes on by itself.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub paused: Option<QueuePause>,

	/// How many times in a row other sessions woke the agent, as in `PromptQueue`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub wakes: Option<u64>,
}
