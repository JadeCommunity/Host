use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;
use tokio::select;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio::time::sleep_until;

/// Why the host looks again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
	/// The person asks.
	Asked,

	/// A client opened the view, or a turn ended.
	Changed,

	/// The agent edited a file, and more edits can follow.
	Edited,
}

/// When the host looks at the changes of one session again. Many reasons at once are one
/// look.
pub(super) struct Schedule {
	/// How long after an edit it looks.
	moment: Duration,

	/// How long after the last look the next one comes, unless the person asks.
	interval: Duration,

	times: Mutex<Times>,
	changed: Notify,
}

#[derive(Default)]
struct Times {
	due: Option<Instant>,
	last: Option<Instant>,
	closed: bool,
}

impl Schedule {
	pub(super) fn new(moment: Duration, interval: Duration) -> Self {
		return Self { moment, interval, times: Mutex::default(), changed: Notify::new() };
	}

	/// Looks again because of `reason`, or earlier when that is due.
	pub(super) fn ask(&self, reason: Reason) {
		let now = Instant::now();
		let mut times = self.lock();
		let rested = times.last.map_or(now, |last| return last + self.interval);

		let at = match reason {
			Reason::Asked => now,
			Reason::Changed => now.max(rested),
			Reason::Edited => (now + self.moment).max(rested),
		};

		times.due = Some(times.due.map_or(at, |due| return due.min(at)));
		drop(times);

		self.changed.notify_one();
	}

	/// Looks no more.
	pub(super) fn close(&self) {
		self.lock().closed = true;
		self.changed.notify_one();
	}

	/// Waits for the next look. Returns whether there is one.
	pub(super) async fn next(&self) -> bool {
		loop {
			let due = {
				let mut times = self.lock();

				if times.closed {
					return false;
				}

				let now = Instant::now();

				if times.due.is_some_and(|due| return due <= now) {
					times.due = None;
					times.last = Some(now);

					return true;
				}

				times.due
			};

			let Some(due) = due else {
				self.changed.notified().await;

				continue;
			};

			select! {
				() = self.changed.notified() => {}
				() = sleep_until(due) => {}
			}
		}
	}

	fn lock(&self) -> MutexGuard<'_, Times> {
		// Each change under the lock is one assignment.
		return self.times.lock().unwrap_or_else(PoisonError::into_inner);
	}
}
