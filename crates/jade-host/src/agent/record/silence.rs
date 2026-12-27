//! A session that waits for work which nobody goes on with (T-0223).
//!
//! Each thing that happens to a session says what follows from it, so somebody always
//! goes on: the session that works, a report that wakes its parent, or the person whom a
//! paused queue waits for. If none of them does, the host has a fault. Nobody would see
//! it, because a parent that waits looks as one that has all it asked for. So the host
//! looks for it now and then, and leaves it to the person.

use super::RecordState;
use super::SessionRecord;
use crate::agent::letter::in_line;
use crate::event_log::Detail;
use crate::event_log::yes_or_no;
use crate::session_store::Assignment;
use crate::session_store::Stage;
use jade_protocol::QueuePause;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use std::sync::Arc;

/// How many looks in a row have to find nobody. One can fall between a change and what
/// follows from it.
const LOOKS: u32 = 2;

/// The same while an agent starts for the session, or gets its reports. Each step of that
/// has a limit, and all of them together end long before.
const LOOKS_AT_A_START: u32 = 10;

impl SessionRecord {
	/// Pauses the queue when the session waits for work that nobody goes on with, and
	/// says so as its error. The person hears of the same work once: from then on it is
	/// overdue, and the session waits for it no longer. Returns whether it paused.
	pub(in crate::agent) fn look_for_silence(&self) -> bool {
		let starts = self.starting.try_lock().is_err() || self.waking.try_lock().is_err();
		let mut state = self.lock();
		let silent = self.find_silent(&state);

		if silent.is_empty() {
			state.silent_looks = 0;

			return false;
		}

		state.silent_looks += 1;

		if state.silent_looks < if starts { LOOKS_AT_A_START } else { LOOKS } {
			return false;
		}

		state.silent_looks = 0;

		let mut names = Vec::with_capacity(silent.len());
		let mut overdue = Vec::with_capacity(silent.len());

		for started in &silent {
			state.cache.write_event(
				"nobody-goes-on",
				&[
					("from", Detail::Session(&started.identifier)),
					("starts", yes_or_no(starts)),
					("reported", yes_or_no(started.has_report())),
				],
			);

			let mut started = started.lock();
			let details = started.cache.details();

			names.push(in_line(details.title.as_deref().unwrap_or_else(|| return details.identifier.as_str())));
			overdue.extend(started.let_open_work_go());
		}

		let error = SessionError::new(format!(
			"this session waits for a result of {}, and nothing brings it. Continue the queue or send a message to go on",
			names.join(", ")
		));

		self.show_error(&mut state, Some(error.clone()));
		state.silence = Some(error);
		state.cache.save_told(&overdue);

		self.find_reports(&mut state);
		self.pause(&mut state, Some(QueuePause::TurnNotFinished));
		drop(state);

		return true;
	}

	/// Somebody goes on with the session, so the error that named the silence goes.
	pub(super) fn end_silence(&self, state: &mut RecordState) {
		if let Some(error) = state.silence.take()
			&& state.cache.details().error.as_ref() == Some(&error)
		{
			self.show_error(state, None);
		}
	}

	/// Notes after a turn which sessions still have overdue work and do not work on it.
	/// The person does not hear of it again.
	pub(super) fn note_overdue(&self, state: &RecordState) {
		for started in self.started() {
			let started_state = started.lock();

			let is_overdue = started_state.assignments.iter().any(|work| return work.stage == Stage::Overdue)
				&& started_state.cache.details().state != SessionState::Working;

			drop(started_state);

			if is_overdue {
				state
					.cache
					.write_event("still-nobody-goes-on", &[("from", Detail::Session(&started.identifier))]);
			}
		}
	}

	/// The sessions whose work this one waits for although nobody goes on with it. This
	/// one rests and its queue goes on by itself, so nothing waits for the person, and
	/// those neither work nor wait for others.
	fn find_silent(&self, state: &RecordState) -> Vec<Arc<Self>> {
		let goes_on_by_itself = !state.is_deleted()
			&& state.cache.details().state == SessionState::Active
			&& state
				.cache
				.loaded_content()
				.is_some_and(|content| return content.queue().paused.is_none());

		if !goes_on_by_itself {
			return Vec::new();
		}

		let mut started = self.started();

		started.retain(|started| {
			let mut state = started.lock();

			// One that the person deletes is news in a moment.
			return !state.is_deleted()
				&& state.has_open_work()
				&& state.cache.details().state != SessionState::Working
				&& !started.waits_for_started(&mut state);
		});

		return started;
	}
}

impl RecordState {
	/// Makes the open work overdue. Returns what that changes, each with this session.
	fn let_open_work_go(&mut self) -> Vec<(SessionIdentifier, Assignment)> {
		let session = &self.cache.details().identifier;

		return self
			.assignments
			.iter_mut()
			.filter(|work| return work.stage == Stage::Open)
			.map(|work| {
				work.stage = Stage::Overdue;

				return (session.clone(), work.clone());
			})
			.collect();
	}
}
