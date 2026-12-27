use jade_protocol::HostSessions;
use jade_protocol::method::reason::HostStopping;
use jade_protocol::method::reason::SessionsWorking;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

/// The requests that start a turn or an agent, so that the host can stop
/// between them and never during one (T-0158).
///
/// A turn starts some time after its prompt arrives, because its agent may
/// have to start first. Until the turn shows in the index, the request counts
/// here.
#[derive(Default)]
pub(super) struct Starts {
	state: Mutex<State>,
}

#[derive(Default)]
struct State {
	running: u64,
	closed: bool,
}

/// A request that starts a turn or an agent. Dropping it says that the request
/// ended, with the turn in the index or with an error.
pub(super) struct Start<'starts> {
	starts: &'starts Starts,
}

impl Starts {
	/// Counts a request until the returned value drops.
	///
	/// # Errors
	///
	/// Fails once [`close`](Self::close) succeeded.
	pub(super) fn begin(&self) -> Result<Start<'_>, HostStopping> {
		let mut state = self.lock();

		if state.closed {
			return Err(HostStopping {});
		}

		state.running += 1;
		drop(state);

		return Ok(Start { starts: self });
	}

	/// Whether the host takes no more requests, because it stops.
	pub(super) fn is_closed(&self) -> bool {
		return self.lock().closed;
	}

	/// How many requests run.
	pub(super) fn running(&self) -> u64 {
		return self.lock().running;
	}

	/// Refuses every later request, unless there is work. `count` gets the
	/// number of requests that run and returns the work of the sessions with it.
	///
	/// No request begins while `count` runs, so a turn is in what it returns, or
	/// its prompt is refused.
	///
	/// # Errors
	///
	/// Fails with the work when there is any, and goes on taking requests then.
	pub(super) fn close(&self, count: impl FnOnce(u64) -> HostSessions) -> Result<(), SessionsWorking> {
		let mut state = self.lock();
		let sessions = count(state.running);

		if !sessions.is_idle() {
			return Err(SessionsWorking { sessions });
		}

		state.closed = true;
		drop(state);

		return Ok(());
	}

	/// Refuses every later request, whatever runs, because the host stops now.
	pub(super) fn close_now(&self) {
		self.lock().closed = true;
	}

	fn lock(&self) -> MutexGuard<'_, State> {
		// Each change under the lock is one assignment, so a panic leaves the
		// state usable.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

impl Drop for Start<'_> {
	fn drop(&mut self) {
		self.starts.lock().running -= 1;
	}
}
