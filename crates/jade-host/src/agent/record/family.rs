//! The sessions that the agent of a session started (T-0200).
//!
//! The record of a session holds those of the sessions that it started. A record
//! locks its own state before theirs, and one of theirs never locks that of its
//! parent while it holds its own.

use super::RecordState;
use super::SessionRecord;
use super::Standing;
use crate::agent::prompt::CheckedPrompt;
use jade_protocol::Session;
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

	/// Whether the session can rest without its agent: another one started it, or
	/// the person settled it, and nothing runs or waits for an answer.
	pub(in crate::agent) fn may_rest_without_agent(&self) -> bool {
		return may_rest_without_agent(self.lock().cache.details());
	}

	/// Whether another session started this one, and it waits for the person.
	pub(in crate::agent) fn waits_for_person_in_started(&self) -> bool {
		return is_started_and_waits(self.lock().cache.details());
	}

	/// Whether `prompt` waits in the queue although no turn runs: a started session
	/// wrote it, and the person stopped this one. Only a person, or the parent of
	/// the session, goes past a paused queue.
	pub(in crate::agent) fn keeps_waiting(&self, prompt: &CheckedPrompt) -> bool {
		let mut state = self.lock();
		let parent = state.cache.details().parent.clone();

		let is_from_started = prompt
			.senders
			.iter()
			.any(|sender| return Some(&sender.session) != parent.as_ref());

		return is_from_started && state.cache.content().queue().paused.is_some();
	}

	/// Whether the person settled the session.
	pub(in crate::agent) fn is_settled(&self) -> bool {
		return self.lock().cache.details().state == SessionState::Settled;
	}

	/// Whether the person deleted the session, and did not come back to it.
	pub(in crate::agent) fn is_deleted(&self) -> bool {
		return self.lock().standing == Standing::Deleted;
	}

	/// Whether another session can write to this one. Nobody reads what one gets
	/// that the person settled or deleted.
	pub(in crate::agent) fn hears_others(&self) -> bool {
		let state = self.lock();

		return state.standing == Standing::Kept && state.cache.details().state != SessionState::Settled;
	}

	/// Settles a session that the person settled while others that it started
	/// worked, once none of them does and no report is about to wake it. Returns
	/// whether it settled.
	pub(in crate::agent) fn settle_when_done(&self) -> bool {
		let mut state = self.lock();

		self.find_reports(&mut state);

		let settles =
			state.cache.details().state == SessionState::Active && self.may_settle(&state) && !state.can_take_reports();

		if settles {
			self.change_state(&mut state, SessionState::Settled);
		}

		drop(state);

		return settles;
	}

	/// Whether the person settled the session meanwhile, and no report is to come.
	pub(super) fn may_settle(&self, state: &RecordState) -> bool {
		return state.cache.details().settles_after_turn && !self.expects_reports(state);
	}

	/// Whether a session that this one started works, and the person did not delete
	/// this one.
	pub(super) fn expects_reports(&self, state: &RecordState) -> bool {
		return state.standing == Standing::Kept && self.started().iter().any(|session| return session.works());
	}
}

fn may_rest_without_agent(details: &Session) -> bool {
	let needs_none = details.parent.is_some() || details.state == SessionState::Settled;

	return needs_none && details.state != SessionState::Working && !details.waiting_for_person;
}

const fn is_started_and_waits(details: &Session) -> bool {
	return details.parent.is_some() && details.waiting_for_person;
}
