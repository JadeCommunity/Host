//! The methods of the queue of a session (T-0021). A prompt joins it with
//! `session/prompt` while a turn runs.
//!
//! Every client sees one queue, and any of them can change it, or the host can
//! send a prompt meanwhile. The error `queuedPromptNotFound` says that a prompt
//! left the queue before the request came. The updates of the session say where
//! it went: the transcript has a message with its identifier when it was sent,
//! and otherwise somebody removed it.

use super::Method;
use super::SessionParameters;
use super::error::method_error;
use crate::ImageIdentifier;
use crate::MessageIdentifier;
use crate::SessionIdentifier;
use crate::TextContent;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The parameters of the methods that name only a prompt of a queue:
/// `queue/remove` and `queue/send_now`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueuedPromptParameters {
	pub session: SessionIdentifier,

	/// The prompt, by the message that `session/prompt` returned.
	pub message: MessageIdentifier,
}

/// `queue/edit`: replaces the content of a prompt that waits. Its place stays.
/// Of two edits at the same time, the last one stays.
///
/// After `queuedPromptNotFound` a client still has the new text, and can offer to
/// send it as another prompt.
#[derive(Debug, Clone, Copy)]
pub struct QueueEdit;

impl Method for QueueEdit {
	const NAME: &'static str = "queue/edit";
	const CHANGES_STATE: bool = true;

	type Parameters = QueueEditParameters;
	type Result = ();
	type Error = QueueEditError;
}

/// The parameters of `queue/edit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueEditParameters {
	pub session: SessionIdentifier,

	/// The prompt, by the message that `session/prompt` returned.
	pub message: MessageIdentifier,

	/// The blocks that the prompt has from now on, in order. An image that is not
	/// among them goes.
	pub content: Vec<QueuedContent>,
}

open_union! {
	/// A block of the new content of a prompt that waits.
	#[derive(Eq)]
	pub enum QueuedContent(tag = "type") {
		/// Text that the person wrote.
		Text(TextContent) = "text",

		/// An image that the prompt has already. An edit adds no images.
		Image(QueuedImage) = "image",
	}
}

/// An image that a prompt keeps after an edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueuedImage {
	/// The image, as a block of the prompt names it.
	pub image: ImageIdentifier,
}

method_error! {
	/// The errors of `queue/edit`. `imageNotFound` says that the prompt does not
	/// have one of the images, as after another edit that took it away.
	pub enum QueueEditError {
		SessionNotFound,
		QueuedPromptNotFound,
		ImageNotFound,
		MentionOutside,
		MentionInvalid,
		PromptTooLarge,
	}
}

/// `queue/remove`: removes a prompt that waits, with its images. The agent never
/// gets it.
///
/// After `queuedPromptNotFound`, a client looks for the message in the transcript.
/// When it is there, the agent has the prompt, and only `session/cancel` stops it.
#[derive(Debug, Clone, Copy)]
pub struct QueueRemove;

impl Method for QueueRemove {
	const NAME: &'static str = "queue/remove";
	const CHANGES_STATE: bool = true;

	type Parameters = QueuedPromptParameters;
	type Result = ();
	type Error = QueueRemoveError;
}

method_error! {
	/// The errors of `queue/remove`.
	pub enum QueueRemoveError {
		SessionNotFound,
		QueuedPromptNotFound,
	}
}

/// `queue/move`: moves a prompt that waits to another place of the queue.
///
/// The new place is next to another prompt and no number, so that it stays right
/// when the queue changes meanwhile.
#[derive(Debug, Clone, Copy)]
pub struct QueueMove;

impl Method for QueueMove {
	const NAME: &'static str = "queue/move";
	const CHANGES_STATE: bool = true;

	type Parameters = QueueMoveParameters;
	type Result = ();
	type Error = QueueMoveError;
}

/// The parameters of `queue/move`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueMoveParameters {
	pub session: SessionIdentifier,

	/// The prompt that moves, by the message that `session/prompt` returned.
	pub message: MessageIdentifier,

	/// The prompt that runs right after it from now on. Left out, the prompt goes
	/// to the end of the queue.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<MessageIdentifier>,
}

method_error! {
	/// The errors of `queue/move`. `queuedPromptNotFound` names which of the two
	/// prompts left the queue.
	pub enum QueueMoveError {
		SessionNotFound,
		QueuedPromptNotFound,
	}
}

/// `queue/send_now`: sends a prompt that waits before the others.
///
/// When a turn runs, the host cancels it, and the prompt goes when that turn
/// ended. Otherwise the prompt goes at once, and an agent starts for it when none
/// runs.
///
/// This cancel does not pause the queue. A queue that was paused stays so for the
/// other prompts. `session/cancel` while the turn still ends takes the request
/// back, and the prompt stays first in the queue.
///
/// Each error comes before the turn is cancelled, and the prompt stays in the
/// queue. After `imagesNotTaken` and `imageTypeNotTaken`, the person can pick
/// another model or edit the images away.
#[derive(Debug, Clone, Copy)]
pub struct QueueSendNow;

impl Method for QueueSendNow {
	const NAME: &'static str = "queue/send_now";
	const CHANGES_STATE: bool = true;

	type Parameters = QueuedPromptParameters;
	type Result = ();
	type Error = QueueSendNowError;
}

method_error! {
	/// The errors of `queue/send_now`.
	pub enum QueueSendNowError {
		SessionNotFound,
		SessionNotOpen,
		QueuedPromptNotFound,
		ProjectFolderMissing,
		AgentNotReady,
		HostStopping,
		ImagesNotTaken,
		ImageTypeNotTaken,
	}
}

/// `queue/continue`: lets a paused queue go on. The first prompt goes at once, or
/// when the turn that runs finished. An agent starts for it when none runs.
///
/// A queue that is empty or not paused stays as it is, so a second client that
/// asks the same gets no error.
///
/// After an error the queue is still paused, and the person can try again.
#[derive(Debug, Clone, Copy)]
pub struct QueueContinue;

impl Method for QueueContinue {
	const NAME: &'static str = "queue/continue";
	const CHANGES_STATE: bool = true;

	type Parameters = SessionParameters;
	type Result = ();
	type Error = QueueContinueError;
}

method_error! {
	/// The errors of `queue/continue`.
	pub enum QueueContinueError {
		SessionNotFound,
		SessionNotOpen,
		ProjectFolderMissing,
		AgentNotReady,
		HostStopping,
		ImagesNotTaken,
		ImageTypeNotTaken,
	}
}
