//! What the host decides about the sessions, one line for each thing, so that a run can
//! be explained afterwards (D-0169).
//!
//! A line has the time, a word of this code, and details that are such words,
//! identifiers that the host made, and numbers. [`Detail`] takes nothing else, so no line has
//! a text of a person or of an agent, a title, a command, a path or a secret.
//!
//! `agent-ended` without `agent-ends` before it is an agent that ended by itself, and
//! `turn-started` without its `turn-ended` is a turn that ran when the host was killed.
//!
//! Whoever writes a line can hold the lock of a session. So the line only joins a queue,
//! and a thread takes it to the disk. When the disk is slower than that, the newest lines
//! are lost and the log says how many, and one that cannot be written stops nothing.

use crate::state::RotatingLog;
use humantime::format_rfc3339_millis;
use jade_protocol::MessageIdentifier;
use jade_protocol::SessionIdentifier;
use std::fmt::Write as _;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::Duration;
use std::time::SystemTime;

/// The name of the file, in the folder of the logs.
pub const EVENT_LOG_FILE_NAME: &str = "events.log";

/// How large the file gets before it rotates, in bytes, and how many older ones the
/// host keeps. A line takes about 150 bytes.
const FILE_BYTES: u64 = 4 * 1024 * 1024;
const OLDER_FILES: usize = 2;

/// The most lines that wait for the disk.
const WAITING_LINES: usize = 4096;

/// How long a host that ends waits for the last lines.
const LAST_LINES_LIMIT: Duration = Duration::from_secs(1);

/// The log of the events of a host. Clones write to the same file.
#[derive(Debug, Clone, Default)]
pub struct EventLog {
	/// Nothing when the host keeps no log.
	queue: Option<Arc<Queue>>,
}

/// A detail of an event.
#[derive(Debug, Clone, Copy)]
pub enum Detail<'a> {
	Word(&'static str),
	Session(&'a SessionIdentifier),

	/// A turn, or work by its first turn. The host makes the identifier of a prompt.
	Turn(&'a MessageIdentifier),

	Number(i64),
}

#[derive(Debug)]
struct Queue {
	/// Nothing once the host ends.
	lines: Option<SyncSender<String>>,

	/// How many lines found no place since the last one that did.
	lost: Arc<AtomicU64>,

	/// Closes when the thread wrote every line.
	written: Mutex<Receiver<()>>,
}

impl EventLog {
	/// Opens the file at `path`, which rotates by size.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be opened, and when no thread can start.
	pub fn open(path: &Path) -> io::Result<Self> {
		let mut file = RotatingLog::open(path, FILE_BYTES, OLDER_FILES)?;
		let (lines, waiting) = sync_channel::<String>(WAITING_LINES);
		let (done, written) = sync_channel(0);
		let lost = Arc::new(AtomicU64::new(0));
		let counted = Arc::clone(&lost);

		thread::Builder::new().name("event-log".to_owned()).spawn(move || {
			let _done: SyncSender<()> = done;

			for line in waiting {
				let _ = file.write_all(line.as_bytes());

				let lost = counted.swap(0, Ordering::Relaxed);

				if lost > 0 {
					let count = Detail::Number(i64::try_from(lost).unwrap_or(i64::MAX));

					let _ = file.write_all(format_line("lines-lost", &[("count", count)]).as_bytes());
				}
			}
		})?;

		return Ok(Self { queue: Some(Arc::new(Queue { lines: Some(lines), lost, written: written.into() })) });
	}

	/// Writes that `event` happened. Returns at once, whatever the disk does.
	pub fn write(&self, event: &'static str, details: &[(&'static str, Detail<'_>)]) {
		let Some(Queue { lines: Some(lines), lost, .. }) = self.queue.as_deref() else {
			return;
		};

		if lines.try_send(format_line(event, details)).is_err() {
			lost.fetch_add(1, Ordering::Relaxed);
		}
	}
}

impl Drop for Queue {
	fn drop(&mut self) {
		self.lines = None;

		if let Ok(written) = self.written.get_mut() {
			let _ = written.recv_timeout(LAST_LINES_LIMIT);
		}
	}
}

impl Detail<'_> {
	/// The word `value` when it is one of `known`. A plugin can give another value, which is a
	/// text that the host does not know.
	#[must_use]
	pub fn known(known: &'static [&'static str], value: &str) -> Self {
		return Self::Word(known.iter().find(|known| return **known == value).copied().unwrap_or("unknown"));
	}
}

/// Whether something is so.
#[must_use]
pub const fn yes_or_no(value: bool) -> Detail<'static> {
	return Detail::Word(if value { "yes" } else { "no" });
}

fn format_line(event: &'static str, details: &[(&'static str, Detail<'_>)]) -> String {
	let mut line = String::with_capacity(160);

	let _ = write!(line, "{} {event}", format_rfc3339_millis(SystemTime::now()));

	for (name, detail) in details {
		let _ = match detail {
			Detail::Word(word) => write!(line, " {name}={word}"),
			Detail::Session(session) => write!(line, " {name}={session}"),
			Detail::Turn(turn) => write!(line, " {name}={turn}"),
			Detail::Number(number) => write!(line, " {name}={number}"),
		};
	}

	line.push('\n');

	return line;
}

#[cfg(test)]
mod tests {
	use super::Detail;
	use super::EventLog;
	use super::WAITING_LINES;
	use jade_protocol::SessionIdentifier;
	use jade_protocol::StopReason;
	use std::fs;
	use std::fs::OpenOptions;
	use std::process::Command;
	use std::time::Duration;
	use std::time::Instant;

	#[test]
	fn a_line_has_the_time_the_event_and_its_details_and_no_text_of_a_plugin() {
		let directory = tempfile::tempdir().expect("a temporary folder");
		let path = directory.path().join("events.log");
		let log = EventLog::open(&path).expect("the log opens");
		let session = SessionIdentifier::new("3f2a");

		for reason in ["turnEnded", "because the person said so"] {
			log.write(
				"turn-ended",
				&[
					("session", Detail::Session(&session)),
					("reason", Detail::known(StopReason::KNOWN, reason)),
					("reports", Detail::Number(2)),
				],
			);
		}

		drop(log);

		let text = fs::read_to_string(&path).expect("the log reads");
		let lines: Vec<_> = text.lines().map(|line| return line.split_once(' ').expect("a time")).collect();

		assert_eq!(lines[0].1, "turn-ended session=3f2a reason=turnEnded reports=2");
		assert_eq!(lines[1].1, "turn-ended session=3f2a reason=unknown reports=2");
		assert!(humantime::parse_rfc3339(lines[0].0).is_ok());
	}

	/// A pipe that nobody reads is a disk that does not answer.
	#[test]
	fn a_disk_that_does_not_answer_holds_nobody_up() {
		let directory = tempfile::tempdir().expect("a temporary folder");
		let path = directory.path().join("events.log");

		assert!(Command::new("mkfifo").arg(&path).status().expect("mkfifo runs").success());

		let pipe = OpenOptions::new().read(true).write(true).open(&path).expect("the pipe opens");

		let log = EventLog::open(&path).expect("the log opens");
		let start = Instant::now();

		for number in 0..i64::try_from(WAITING_LINES * 2).expect("a small number") {
			log.write("turn-started", &[("number", Detail::Number(number))]);
		}

		assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
		drop(log);
		assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
		drop(pipe);
	}
}
