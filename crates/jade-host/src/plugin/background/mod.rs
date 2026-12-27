//! The programs that run beside a plugin, which gets their answers as events
//! (T-0241).
//!
//! Each instance of a plugin has its own [`BackgroundPrograms`], and dropping
//! them ends what still runs. The plugin has one [`ProgramBounds`], from which
//! its programs take their turns and the room for their outputs.

use self::folders::allowed_folder;
#[cfg(test)]
pub(super) use self::folders::find_allowed;
use super::bindings::background::exports::jade::host::program_events::EndedProgram;
use super::bindings::background::exports::jade::host::program_events::Outcome;
use super::bindings::background::jade::host::background_programs::Limits;
use super::bindings::background::jade::host::background_programs::Refusal;
use super::loaded::Plugin;
use super::log::shorten;
use crate::process::RunFailure;
use crate::process::RunLimits;
use crate::process::run_in_group;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::AbortHandle;
use tokio::task::JoinSet;
use tokio::time::timeout;

pub(super) mod environment;
mod folders;
pub(super) mod git;

/// How many programs of all plugins run at once, and how many of one plugin. The
/// others wait for their turn.
const PROGRAMS_OF_HOST: usize = 8;
const PROGRAMS_OF_PLUGIN: usize = 4;

/// How many programs the host keeps for an instance: those that wait or run, and
/// those whose output the plugin did not release.
const KEPT_PROGRAMS: usize = 64;

/// The longest that a program may run, whatever the plugin asks for.
const LONGEST_RUN: Duration = Duration::from_mins(5);

/// The most that a program may write to each of its streams, whatever the plugin
/// asks for.
const OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// The most that the outputs which the host keeps for a plugin take together.
const KEPT_BYTES: usize = 64 * 1024 * 1024;

/// The most that a plugin reads at once.
const READ_BYTES: usize = 1024 * 1024;

/// The most of the standard error that a plugin gets.
const STANDARD_ERROR_BYTES: usize = 16 * 1024;

/// What the plugins of a host share to run programs beside themselves.
#[derive(Clone)]
pub(super) struct HostPrograms {
	turns: Arc<Semaphore>,
	folders: ProgramFolders,
}

impl HostPrograms {
	pub(super) fn new(folders: ProgramFolders) -> Self {
		return Self { turns: Arc::new(Semaphore::new(PROGRAMS_OF_HOST)), folders };
	}
}

/// Tells in which folders a person works with agents. Without it there are none,
/// so a plugin may use no folder.
#[derive(Clone, Default)]
pub(super) struct ProgramFolders(Option<Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>>);

impl ProgramFolders {
	pub(super) fn new(folders: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static) -> Self {
		return Self(Some(Arc::new(folders)));
	}

	fn list(&self) -> Vec<PathBuf> {
		return self.0.as_ref().map_or_default(|folders| return folders());
	}
}

impl fmt::Debug for ProgramFolders {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return formatter.debug_tuple("ProgramFolders").field(&self.0.is_some()).finish();
	}
}

/// The bounds that the programs of one plugin share, and who hears that they
/// ended.
pub(super) struct ProgramBounds {
	host: HostPrograms,
	turns: Semaphore,

	/// How many bytes the outputs take that the host keeps for the plugin.
	kept: Arc<AtomicUsize>,

	last: AtomicU32,
	plugin: Weak<Plugin>,
}

impl ProgramBounds {
	pub(super) fn new(host: HostPrograms, plugin: Weak<Plugin>) -> Self {
		return Self {
			host,
			turns: Semaphore::new(PROGRAMS_OF_PLUGIN),
			kept: Arc::default(),
			last: AtomicU32::new(0),
			plugin,
		};
	}

	/// Runs `command` in `folder` when its turn comes, and then tells the plugin.
	async fn run_and_tell(self: Arc<Self>, program: u32, command: Command, folder: PathBuf, limits: RunLimits) {
		let ended = self.run(program, command, folder, limits).await;

		// The task of the program ends with the instance, which this call can drop. So the call has its own.
		if let Some(plugin) = self.plugin.upgrade() {
			tokio::spawn(plugin.tell_ended(ended));
		}
	}

	async fn run(&self, program: u32, mut command: Command, folder: PathBuf, limits: RunLimits) -> Ended {
		let failed = |outcome| return Ended { program, outcome, output: None, standard_error: String::new() };

		// Nobody closes them, so both wait until it is the turn of the program. That of the plugin comes first, so
		// that its queue takes no turn from another plugin.
		let _of_plugin = self.turns.acquire().await;
		let _of_host = self.host.turns.acquire().await;

		// A folder on a disk that does not answer must not hold the turn for ever.
		let folder = match timeout(limits.timeout, allowed_folder(self.host.folders.clone(), folder)).await {
			Ok(Some(folder)) => folder,
			Ok(None) => return failed(Outcome::FolderRefused),
			Err(_) => return failed(Outcome::TimedOut),
		};

		command.current_dir(folder);

		// Dropping the group ends what the program left in the background.
		let completed = match run_in_group(command, limits).await {
			Ok((completed, _)) => completed,
			Err(RunFailure::TimedOut) => return failed(Outcome::TimedOut),
			Err(RunFailure::OutputTooLarge) => return failed(Outcome::OutputTooLarge),
			Err(RunFailure::Spawn(_) | RunFailure::Wait(_)) => return failed(Outcome::NotStarted),
		};

		let Some(output) = self.keep(completed.standard_output) else {
			return failed(Outcome::OutputTooLarge);
		};

		return Ended {
			program,
			outcome: outcome_of(completed.status),
			output: Some(output),
			standard_error: shorten(&String::from_utf8_lossy(&completed.standard_error), STANDARD_ERROR_BYTES),
		};
	}

	/// Takes room for `bytes`. Nothing when there is not enough.
	fn keep(&self, mut bytes: Vec<u8>) -> Option<KeptOutput> {
		bytes.shrink_to_fit();

		let length = u32::try_from(bytes.len()).ok()?;
		let fits = |kept: usize| return Some(kept + bytes.len()).filter(|kept| return *kept <= KEPT_BYTES);

		self.kept.try_update(Ordering::Relaxed, Ordering::Relaxed, fits).ok()?;

		return Some(KeptOutput { bytes, length, kept: Arc::clone(&self.kept) });
	}
}

fn outcome_of(status: ExitStatus) -> Outcome {
	return status.code().map_or(Outcome::Signaled, Outcome::Exited);
}

/// The standard output of a program that ended. It gives its room back when it
/// drops.
struct KeptOutput {
	bytes: Vec<u8>,
	length: u32,
	kept: Arc<AtomicUsize>,
}

impl Drop for KeptOutput {
	fn drop(&mut self) {
		// The bytes can be gone already, to whoever took them.
		self.kept.fetch_sub(self.length as usize, Ordering::Relaxed);
	}
}

/// A program that is over, before its plugin knows.
pub(super) struct Ended {
	pub(super) program: u32,
	outcome: Outcome,
	output: Option<KeptOutput>,
	standard_error: String,
}

enum Program {
	/// It waits for its turn or runs, or the plugin did not hear of its end yet.
	Started(AbortHandle),

	Ended(KeptOutput),
}

/// The programs that one instance of a plugin started. Dropping it ends those that
/// run or wait.
pub(super) struct BackgroundPrograms {
	/// Nothing for a plugin whose manifest does not declare the interface.
	bounds: Option<Arc<ProgramBounds>>,

	programs: HashMap<u32, Program>,
	tasks: JoinSet<()>,
}

impl BackgroundPrograms {
	pub(super) fn new(bounds: Option<Arc<ProgramBounds>>) -> Self {
		return Self { bounds, programs: HashMap::new(), tasks: JoinSet::new() };
	}

	/// Whether the manifest of the plugin declares the interface.
	pub(super) const fn is_declared(&self) -> bool {
		return self.bounds.is_some();
	}

	/// Starts `command` in `folder` once its turn comes, and returns its number.
	pub(super) fn start(&mut self, command: Command, folder: String, limits: Limits) -> Result<u32, Refusal> {
		let bounds = self.bounds.as_ref().ok_or(Refusal::NotDeclared)?;

		if self.programs.len() >= KEPT_PROGRAMS {
			return Err(Refusal::TooManyPrograms);
		}

		let limits = RunLimits {
			timeout: Duration::from_millis(u64::from(limits.timeout_milliseconds)).min(LONGEST_RUN),
			output_bytes: (limits.output_bytes as usize).min(OUTPUT_BYTES),
		};

		let program = bounds.last.fetch_add(1, Ordering::Relaxed).wrapping_add(1);

		// The set keeps the tasks that ended until somebody asks for them.
		while self.tasks.try_join_next().is_some() {}

		let task = Arc::clone(bounds).run_and_tell(program, command, PathBuf::from(folder), limits);

		self.programs.insert(program, Program::Started(self.tasks.spawn(task)));

		return Ok(program);
	}

	/// The part of the output of `program` from `offset` on, when the host keeps one.
	pub(super) fn read(&self, program: u32, offset: u32, length: u32) -> Option<Vec<u8>> {
		let Program::Ended(output) = self.programs.get(&program)? else {
			return None;
		};

		let rest = output.bytes.get(offset as usize..).unwrap_or_default();
		let length = rest.len().min(length as usize).min(READ_BYTES);

		return Some(rest[..length].to_vec());
	}

	/// Takes the output of `program`, which the host then forgets, when it keeps one.
	pub(super) fn take(&mut self, program: u32) -> Option<Vec<u8>> {
		if !matches!(self.programs.get(&program)?, Program::Ended(_)) {
			return None;
		}

		let Some(Program::Ended(mut output)) = self.programs.remove(&program) else {
			return None;
		};

		return Some(std::mem::take(&mut output.bytes));
	}

	/// Forgets `program`, and ends it when it is not over.
	pub(super) fn release(&mut self, program: u32) {
		if let Some(Program::Started(task)) = self.programs.remove(&program) {
			task.abort();
		}
	}

	/// Whether the plugin waits for the end of `program`. It does not when it
	/// released it, and when another instance started it.
	pub(super) fn is_waiting_for(&self, program: u32) -> bool {
		return matches!(self.programs.get(&program), Some(Program::Started(_)));
	}

	/// Keeps the output of a program that is over, and returns what the plugin hears.
	pub(super) fn end(&mut self, ended: Ended) -> EndedProgram {
		let Ended { program, outcome, output, standard_error } = ended;
		let output = output.filter(|output| return output.length > 0);
		let output_bytes = output.as_ref().map_or(0, |output| return output.length);

		match output {
			Some(output) => self.programs.insert(program, Program::Ended(output)),
			None => self.programs.remove(&program),
		};

		return EndedProgram { program, outcome, output_bytes, standard_error };
	}

	/// Ends every program, and returns once their processes got the signal.
	pub(super) async fn shut_down(mut self) {
		self.tasks.shutdown().await;
	}
}
