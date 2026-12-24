use super::limits::PluginLimits;
use super::log::PluginLog;
use crate::environment::HostEnvironment;

/// What a host gives its plugins to run with.
#[derive(Debug, Clone)]
pub struct PluginOptions<'a> {
	pub(super) limits: PluginLimits,
	pub(super) environment: HostEnvironment,
	pub(super) runner: Option<&'a [u8]>,
	pub(super) log: PluginLog,
}

impl<'a> PluginOptions<'a> {
	/// Runs the plugins under `limits`. `environment` gives the `PATH` that they
	/// search for the programs their manifests name.
	#[must_use]
	pub fn new(limits: PluginLimits, environment: HostEnvironment) -> Self {
		return Self { limits, environment, runner: None, log: PluginLog::default() };
	}

	/// Runs the plugins that have a `server.js` in `component`, the component of
	/// `jade-runner` (D-0112). Without it they do not load.
	#[must_use]
	pub const fn with_runner(mut self, component: &'a [u8]) -> Self {
		self.runner = Some(component);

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
