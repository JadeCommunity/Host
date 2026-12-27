use crate::AgentIdentifier;
use crate::AgentSessionIdentifier;
use crate::ProjectIdentifier;
use crate::SessionIdentifier;
use crate::SessionWorktree;
use crate::Timestamp;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// Where a session is, as the sidebar groups sessions (D-0069).
	pub enum SessionState {
		/// A turn runs.
		Working = "working",

		/// No turn runs, and the person has not settled the session.
		Active = "active",

		/// The person settled the session. The host keeps this in the index.
		Settled = "settled",
	}
}

/// A session of the index: what the host knows about a session without its
/// transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
// Each one is a fact of its own that a client shows, and they are members of the protocol.
#[allow(clippy::struct_excessive_bools)]
pub struct Session {
	pub identifier: SessionIdentifier,

	/// The agent that runs the session.
	pub agent: AgentIdentifier,

	/// The agent's own identifier of the session, once the agent gave one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub agent_session: Option<AgentSessionIdentifier>,

	/// The project the session belongs to (D-0045). Absent, the session has no
	/// project, and its agent runs in a folder that the host made for this
	/// session alone (D-0143).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub project: Option<ProjectIdentifier>,

	/// The session whose agent started this one (T-0200). It never changes. Another
	/// session can have started the parent too, at any depth. Absent, a person
	/// started the session.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent: Option<SessionIdentifier>,

	/// The title that the agent gave. Until then, the first line of the
	/// person's first prompt that says something, cut to fit a list (T-0153).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,

	pub state: SessionState,

	/// Whether a permission request or a question waits for the person.
	pub waiting_for_person: bool,

	/// Whether the session settles when its turn ends and no prompt of the queue
	/// follows, because the person settled it while the turn runs (D-0041). Only
	/// a session with a turn has it set, or one whose started sessions still work
	/// (T-0200), and `session/bring_back` takes it away.
	/// The host forgets it when it stops without ending the turn, and the session
	/// is active then.
	#[serde(default)]
	pub settles_after_turn: bool,

	/// Whether the queue of the session is paused, so that its prompts wait for
	/// the person (T-0021). The queue itself says why.
	#[serde(default)]
	pub queue_paused: bool,

	/// Whether the queue is paused because other sessions woke the agent too often
	/// in a row, the pause `wokenTooOften` (T-0200). Only the person lets it go on.
	#[serde(default)]
	pub woken_too_often: bool,

	/// What stopped the agent of the session, until the agent starts again.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<SessionError>,

	pub created_at: Timestamp,

	/// When the session last changed.
	pub updated_at: Timestamp,

	/// The lines that the diffs of the session added (D-0091). A diff that
	/// replaces an earlier one of the same identifier counts once.
	#[serde(default)]
	pub lines_added: u64,

	/// The lines that the diffs of the session removed.
	#[serde(default)]
	pub lines_removed: u64,

	/// The worktrees that the session got when it started, at most one of each
	/// repository (T-0248). Empty, it works in the folder of its project.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub worktrees: Vec<SessionWorktree>,
}

/// What stopped the agent of a session, as the host saw it (T-0010): the
/// start limit passed, a call into the plugin failed, or the agent's process
/// ended with an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionError {
	/// What went wrong, for the person.
	pub message: String,

	/// The last lines that the agent wrote to its standard error, oldest
	/// first, when its process ended with an error.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub standard_error: Vec<String>,
}

impl SessionError {
	/// An error with `message`, and nothing from the agent.
	#[must_use]
	pub fn new(message: impl Into<String>) -> Self {
		return Self { message: message.into(), standard_error: Vec::new() };
	}
}

/// The update of kind `session/details`: some fields of the session changed.
/// A field left out stays as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetailsUpdate {
	pub session: SessionIdentifier,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub agent_session: Option<AgentSessionIdentifier>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub state: Option<SessionState>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub waiting_for_person: Option<bool>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub settles_after_turn: Option<bool>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub queue_paused: Option<bool>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub woken_too_often: Option<bool>,

	/// The error of the session. `null` clears it, as when the agent starts
	/// again.
	#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::nullable::deserialize")]
	// Left out keeps the error, `null` clears it and a value sets it, so the
	// field needs the two layers of options.
	#[allow(clippy::option_option)]
	pub error: Option<Option<SessionError>>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub updated_at: Option<Timestamp>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub lines_added: Option<u64>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub lines_removed: Option<u64>,

	/// All the worktrees of the session, when one changed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub worktrees: Option<Vec<SessionWorktree>>,
}

impl SessionDetailsUpdate {
	/// An update that leaves every field of `session` out.
	#[must_use]
	pub const fn new(session: SessionIdentifier) -> Self {
		return Self {
			session,
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			queue_paused: None,
			woken_too_often: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
			worktrees: None,
		};
	}
}
