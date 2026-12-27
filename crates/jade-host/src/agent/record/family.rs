//! The sessions that the agent of a session started (T-0200).
//!
//! The record of a session holds those of the sessions that it started, and each of
//! them can have started others, at any depth. Locks go from the top down: a record
//! can lock the states of those under it while it holds its own, and never that of
//! one above it. What a change means for those above is looked at after it, with no
//! lock held.
//!
//! A session has not finished what its parent asked for while it waits for a report
//! itself. It rests then, without a turn, and its parent hears of it once at the
//! end, and not at each level.

use super::RecordState;
use super::SessionRecord;
use super::overview::Sign;
use crate::agent::prompt::CheckedPrompt;
use crate::session_store::DeletedSession;
use jade_protocol::QueuePause;
use jade_protocol::Session;
use jade_protocol::SessionState;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::sync::Weak;

/// Who started a session, and which sessions it started.
#[derive(Default)]
pub(super) struct Family {
	parent: OnceLock<Weak<SessionRecord>>,

	/// Oldest first.
	started: Mutex<Vec<Arc<SessionRecord>>>,
}

impl SessionRecord {
	/// The agent of this session started `session`, which no other one did.
	pub(in crate::agent) fn add_started(self: &Arc<Self>, session: &Arc<Self>) {
		let _ = session.family.parent.set(Arc::downgrade(self));

		self.family
			.started
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.push(Arc::clone(session));

		session.tell_overviews(Sign::State);
	}

	/// The person deleted `started`, which is gone. The agent of this session hears of it
	/// when `deleted` names it, as it hears of one that was stopped.
	pub(in crate::agent) fn forget_started(&self, started: &Self, deleted: Option<DeletedSession>) {
		let mut state = self.lock();

		self.family
			.started
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.retain(|session| return session.identifier != started.identifier);

		state.deleted.extend(deleted);
		self.find_reports(&mut state);
		drop(state);
		started.tell_overviews(Sign::State);
	}

	/// The session whose agent started this one.
	pub(in crate::agent) fn parent(&self) -> Option<Arc<Self>> {
		return self.family.parent.get()?.upgrade();
	}

	/// The sessions that the agent of this one started, oldest first.
	pub(in crate::agent) fn started(&self) -> Vec<Arc<Self>> {
		return self.family.started.lock().unwrap_or_else(PoisonError::into_inner).clone();
	}

	/// Every session under this one, at all levels, each after the one that started
	/// it.
	pub(in crate::agent) fn below(&self) -> Vec<Arc<Self>> {
		let mut below = self.started();
		let mut next = 0;

		while let Some(session) = below.get(next).cloned() {
			below.extend(session.started());
			next += 1;
		}

		return below;
	}

	/// How many sessions under this one have not finished, at all levels.
	pub(in crate::agent) fn count_unfinished_below(&self) -> usize {
		return self
			.below()
			.iter()
			.filter(|session| return session.works() || session.is_awaited())
			.count();
	}

	/// How many of the sessions that this one started it still waits for.
	pub(in crate::agent) fn count_awaited(&self) -> usize {
		return self.started().iter().filter(|session| return session.is_awaited()).count();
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
	/// wrote it, and the person stopped this one, or other sessions woke this one too
	/// often. Only a person goes past a paused queue, and the parent of the session
	/// past one that is paused for another reason.
	pub(in crate::agent) fn keeps_waiting(&self, prompt: &CheckedPrompt) -> bool {
		if prompt.senders.is_empty() {
			return false;
		}

		let mut state = self.lock();
		let parent = state.cache.details().parent.clone();

		let is_from_started = prompt
			.senders
			.iter()
			.any(|sender| return Some(&sender.session) != parent.as_ref());

		return match state.cache.content().queue().paused {
			None => self.was_woken_too_often(&state),
			Some(QueuePause::WokenTooOften) => true,
			Some(_) => is_from_started || self.was_woken_too_often(&state),
		};
	}

	/// Whether the person settled the session.
	pub(in crate::agent) fn is_settled(&self) -> bool {
		return self.lock().cache.details().state == SessionState::Settled;
	}

	/// Whether the person deletes the session.
	pub(in crate::agent) fn is_deleted(&self) -> bool {
		return self.lock().is_deleted();
	}

	/// Whether the parent asked for something here and did not hear how it ended.
	pub(in crate::agent) fn is_owed(&self) -> bool {
		let has_untold = self.lock().assignments.iter().any(|work| return !work.stage.is_told());

		return has_untold || self.is_awaited();
	}

	/// Whether another session can write to this one. Nobody reads what one gets
	/// that the person settled or deleted.
	pub(in crate::agent) fn hears_others(&self) -> bool {
		let state = self.lock();

		return !state.is_deleted() && state.cache.details().state != SessionState::Settled;
	}

	/// Settles a session that the person settled while others under it worked, once
	/// nothing goes on there and no report is about to wake it. Returns whether it
	/// settled.
	pub(in crate::agent) fn settle_when_done(&self) -> bool {
		let mut state = self.lock();

		let settles = state.cache.details().state == SessionState::Active
			&& self.may_settle(&state)
			&& !self.is_about_to_wake(&mut state);

		if settles {
			self.change_state(&mut state, SessionState::Settled);
		}

		drop(state);

		return settles;
	}

	/// Whether the person settled the session meanwhile, and nothing goes on under
	/// it.
	pub(super) fn may_settle(&self, state: &RecordState) -> bool {
		return state.cache.details().settles_after_turn && !self.has_moving_started();
	}

	/// Whether something goes on under this session without the person.
	pub(super) fn has_moving_started(&self) -> bool {
		return self.started().iter().any(|session| return session.is_moving());
	}

	/// Whether something goes on in this session or under it without the person: a
	/// turn runs, or a report is about to wake an agent.
	fn is_moving(&self) -> bool {
		let mut state = self.lock();

		return state.cache.details().state == SessionState::Working
			|| self.is_about_to_wake(&mut state)
			|| self.has_moving_started();
	}

	/// Whether a report of a session that this one started is to come, also when it
	/// waits for the person first, or the news that the person deleted one. The person does
	/// not delete this one.
	pub(super) fn expects_reports(&self, state: &RecordState) -> bool {
		let expects = || {
			return !state.deleted.is_empty() || self.started().iter().any(|session| return session.is_awaited());
		};

		return !state.is_deleted() && expects();
	}

	/// Whether the parent has something to come from this session: it asked for a turn
	/// that it did not hear about, or a message of it waits here and goes on without
	/// another one of it.
	fn is_awaited(&self) -> bool {
		let state = self.lock();

		if state.has_open_work() {
			return true;
		}

		let parent = state.cache.details().parent.as_ref();

		return state.cache.loaded_content().is_some_and(|content| {
			let queue = content.queue();

			// The person decides whether one that was woken too often goes on, so it is still to come.
			return matches!(queue.paused, None | Some(QueuePause::WokenTooOften))
				&& queue.prompts.iter().any(|prompt| {
					return prompt.senders.iter().any(|sender| return Some(&sender.session) == parent);
				});
		});
	}

	/// Whether the session has not finished although no turn of it runs: it waits for
	/// a session that it started. One that is settled or paused does not go on by
	/// itself, so its parent hears of it now. One that other sessions woke too often
	/// has not finished, because the person decides whether it goes on.
	pub(super) fn waits_for_started(&self, state: &mut RecordState) -> bool {
		if state.cache.details().state == SessionState::Settled || !self.expects_reports(state) {
			return false;
		}

		return matches!(state.cache.content().queue().paused, None | Some(QueuePause::WokenTooOften));
	}
}

fn may_rest_without_agent(details: &Session) -> bool {
	let needs_none = details.parent.is_some() || details.state == SessionState::Settled;

	return needs_none && details.state != SessionState::Working && !details.waiting_for_person;
}

const fn is_started_and_waits(details: &Session) -> bool {
	return details.parent.is_some() && details.waiting_for_person;
}
