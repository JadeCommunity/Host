//! The sessions that the agent of a session started (T-0200).
//!
//! The record of a session holds those of the sessions that it started. A record
//! locks its own state before theirs, and one of theirs never locks that of its
//! parent while it holds its own.

use super::RecordState;
use super::SessionRecord;
use jade_protocol::SessionState;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::sync::Weak;

/// Who started a session, and which sessions it started. A started session
/// starts none (D-0160).
#[derive(Default)]
pub(super) struct Family {
	parent: OnceLock<Weak<SessionRecord>>,

	/// Oldest first.
	started: Mutex<Vec<Arc<SessionRecord>>>,
}

impl SessionRecord {
	/// The agent of this session started `session`, which no other one did.
	pub(in crate::agent) fn add_started(self: &Arc<Self>, session: Arc<Self>) {
		let _ = session.family.parent.set(Arc::downgrade(self));

		self.family.started.lock().unwrap_or_else(PoisonError::into_inner).push(session);
	}

	/// The session whose agent started this one.
	pub(in crate::agent) fn parent(&self) -> Option<Arc<Self>> {
		return self.family.parent.get()?.upgrade();
	}

	/// The sessions that the agent of this one started, oldest first.
	pub(in crate::agent) fn started(&self) -> Vec<Arc<Self>> {
		return self.family.started.lock().unwrap_or_else(PoisonError::into_inner).clone();
	}

	/// Whether the session has a turn, or goes on with its queue.
	pub(in crate::agent) fn works(&self) -> bool {
		return self.lock().cache.details().state == SessionState::Working;
	}

	/// Whether the person settled the session.
	pub(in crate::agent) fn is_settled(&self) -> bool {
		return self.lock().cache.details().state == SessionState::Settled;
	}

	/// Settles a session that the person settled while others that it started
	/// worked, once none of them does. Returns whether it settled.
	pub(in crate::agent) fn settle_when_done(&self) -> bool {
		let mut state = self.lock();
		let details = state.cache.details();
		let settles = details.state == SessionState::Active && self.may_settle(&state);

		if settles {
			self.change_state(&mut state, SessionState::Settled);
		}

		drop(state);

		return settles;
	}

	/// Whether the person settled the session meanwhile, and nothing that it
	/// started works.
	pub(super) fn may_settle(&self, state: &RecordState) -> bool {
		return state.cache.details().settles_after_turn && !self.has_working_started();
	}

	/// Whether a session that this one started works.
	pub(super) fn has_working_started(&self) -> bool {
		return self.started().iter().any(|session| return session.works());
	}
}
