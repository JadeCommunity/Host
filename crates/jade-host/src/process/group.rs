use rustix::process::Pid;
use rustix::process::Signal;
use rustix::process::kill_process_group;
use std::io;
#[cfg(target_os = "macos")]
use std::thread;
#[cfg(target_os = "macos")]
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;
use tokio::process::Child;

/// The process group of a program that the host started. Dropping it kills
/// every process in the group, unless [`release`](Self::release) was called.
///
/// On macOS a signal for a group misses a process that a process of it is
/// starting at that moment, and the new one lives on (T-0206). So a dropped group
/// gets the signal there until it is empty.
///
/// The group's identifier is the program's process identifier, because the
/// host starts the program with `process_group(0)`. Once the program is gone,
/// the identifier stays reserved while a process of the group lives, which is
/// the case the kill is for.
#[derive(Debug)]
pub struct Group {
	leader: Option<Pid>,
}

impl Group {
	/// The group that `child` leads. It holds nothing for a child that
	/// was waited for already.
	#[must_use]
	pub fn of(child: &Child) -> Self {
		let leader = child
			.id()
			.and_then(|identifier| return i32::try_from(identifier).ok())
			.and_then(Pid::from_raw);

		return Self { leader };
	}

	/// Keeps the processes of the group alive when this value is dropped.
	pub const fn release(&mut self) {
		self.leader = None;
	}

	/// Asks every process of the group to end, with `SIGTERM`. The group is
	/// still killed when this value is dropped.
	pub fn terminate(&self) {
		let _ = self.signal(Signal::TERM);
	}

	/// Kills every process of the group now.
	pub fn kill(&self) {
		let _ = self.signal(Signal::KILL);
	}

	/// Sends `signal` to the group. It reaches nothing when the group is empty, which
	/// is what the caller wants.
	fn signal(&self, signal: Signal) -> io::Result<()> {
		if let Some(leader) = self.leader {
			kill_process_group(leader, signal)?;
		}

		return Ok(());
	}
}

impl Drop for Group {
	fn drop(&mut self) {
		let reached = self.signal(Signal::KILL).is_ok();

		#[cfg(target_os = "macos")]
		if let Some(leader) = self.leader
			&& reached
		{
			end_the_rest(leader);
		}

		#[cfg(not(target_os = "macos"))]
		let _ = reached;
	}
}

/// Kills what the signal missed in the group of `leader`, until nothing is left.
///
/// It runs beside the caller, which can be a task that must not wait. A signal that
/// reaches nothing ends it: a process that starts another one is still in the
/// group itself. The system keeps the identifier for as long as the group has a
/// process, so it is not that of another group before.
#[cfg(target_os = "macos")]
fn end_the_rest(leader: Pid) {
	/// A process ends within a few milliseconds, and on a busy machine later.
	const LIMIT: Duration = Duration::from_secs(10);

	const PAUSE: Duration = Duration::from_millis(2);

	let kill = move || {
		let started = Instant::now();

		while started.elapsed() < LIMIT {
			thread::sleep(PAUSE);

			if kill_process_group(leader, Signal::KILL).is_err() {
				return;
			}
		}
	};

	// Without a thread, what got the first signal still ends.
	let _ = thread::Builder::new().name("process-group".to_owned()).spawn(kill);
}
