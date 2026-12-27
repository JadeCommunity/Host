use super::background::ProgramFolders;
use super::limits::PluginLimits;
use super::log::PluginLog;
use crate::environment::HostEnvironment;
use std::path::PathBuf;

/// What a host gives its plugins to run with.
#[derive(Debug, Clone)]
pub struct PluginOptions<'a> {
	pub(super) limits: PluginLimits,
	pub(super) environment: HostEnvironment,
	pub(super) runner: Option<&'a [u8]>,
	pub(super) log: PluginLog,
	pub(super) agent_files: Option<PathBuf>,
	pub(super) program_folders: ProgramFolders,
}

impl<'a> PluginOptions<'a> {
	/// Runs the plugins under `limits`. `environment` gives the `PATH` that they
	/// search for the programs their manifests name.
	#[must_use]
	pub fn new(limits: PluginLimits, environment: HostEnvironment) -> Self {
		return Self {
			limits,
			environment,
			runner: None,
			log: PluginLog::default(),
			agent_files: None,
			program_folders: ProgramFolders::default(),
		};
	}

	/// Runs the plugins that have a `server.js` in `component`, the component of
	/// `jade-runner` (D-0112). Without it they do not load.
	#[must_use]
	pub const fn with_runner(mut self, component: &'a [u8]) -> Self {
		self.runner = Some(component);

		return self;
	}

	/// Writes the files that the agents of default plugins read into `folder`, which
	/// is an absolute path. Without it, a default plugin with such files does not
	/// load.
	#[must_use]
	pub fn with_agent_files(mut self, folder: PathBuf) -> Self {
		self.agent_files = Some(folder);

		return self;
	}

	/// Lets the plugins start programs in the folders that `folders` returns, inside
	/// of them, and in the worktrees of their repositories (T-0241). The host asks
	/// for each program. Without it, a plugin starts none.
	#[must_use]
	pub fn with_program_folders(mut self, folders: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static) -> Self {
		self.program_folders = ProgramFolders::new(folders);

		return self;
	}

	/// Writes what the plugins log, and why their calls failed, to `log`.
	/// Without it both are lost.
	#[must_use]
	pub fn with_log(mut self, log: PluginLog) -> Self {
		self.log = log;

		return self;
	}
}
