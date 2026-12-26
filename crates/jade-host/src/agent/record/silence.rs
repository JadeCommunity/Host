//! A session that waits for work which nobody goes on with (T-0223).
//!
//! Each thing that happens to a session says what follows from it, so somebody always
//! goes on: the session that works, a report that wakes its parent, or the person whom a
//! paused queue waits for. If none of them does, the host has a fault. Nobody would see
//! it, because a parent that waits looks as one that has all it asked for. So the host
//! looks for it now and then, and leaves it to the person.

use super::RecordState;
use super::SessionRecord;
use super::Standing;
use crate::agent::letter::in_line;
use crate::event_log::Detail;
use crate::event_log::yes_or_no;
use jade_protocol::QueuePause;
use jade_protocol::SessionError;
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
	/// says so as its error. The host calls this now and then.
	pub(in crate::agent) fn look_for_silence(&self) {
		let starts = self.starting.try_lock().is_err() || self.waking.try_lock().is_err();
		let mut state = self.lock();

		let Some(started) = self.find_silent(&state) else {
			state.silent_looks = 0;

			return;
		};

		state.silent_looks += 1;

		if state.silent_looks < if starts { LOOKS_AT_A_START } else { LOOKS } {
			return;
		}

		state.silent_looks = 0;

		state.cache.write_event(
			"nobody-goes-on",
			&[
				("from", Detail::Session(&started.identifier)),
				("starts", yes_or_no(starts)),
				("reported", yes_or_no(started.has_report())),
			],
		);

		let details = started.details();
		let name = details.title.as_deref().unwrap_or_else(|| return details.identifier.as_str());

		let error = SessionError::new(format!(
			"this session waits for the result of {}, and nothing brings it. Continue the queue or send a message to go on",
			in_line(name)
		));

		self.show_error(&mut state, Some(error.clone()));
		state.silence = Some(error);

		self.find_reports(&mut state);
		self.pause(&mut state, Some(QueuePause::TurnNotFinished));
		drop(state);
	}

	/// The first session whose work this one waits for although nobody goes on with it.
	/// This one rests and its queue goes on by itself, so nothing waits for the person,
	/// and that one neither works nor waits for others.
	fn find_silent(&self, state: &RecordState) -> Option<Arc<Self>> {
		let goes_on_by_itself = state.standing == Standing::Kept
			&& state.cache.details().state == SessionState::Active
			&& state
				.cache
				.loaded_content()
				.is_some_and(|content| return content.queue().paused.is_none());

		if !goes_on_by_itself {
			return None;
		}

		return self.started().into_iter().find(|started| {
			let mut state = started.lock();

			return state.has_open_work()
				&& state.cache.details().state != SessionState::Working
				&& !started.waits_for_started(&mut state);
		});
	}
}
