use super::background::environment::set_environment;
use super::bindings::jade::host::programs::Failure;
use super::bindings::jade::host::programs::Host;
use super::bindings::jade::host::programs::Limits;
use super::bindings::jade::host::programs::Output;
use crate::environment::HostEnvironment;
use crate::process::RunFailure;
use crate::process::RunLimits;
use crate::process::run;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

/// The host's implementation of the `programs` interface for one plugin.
///
/// The plugin reaches only the programs that its manifest names, found by name
/// on the `PATH` of the host's environment (D-0034, D-0043).
///
/// A plugin asks for a program by the name its manifest gives. For the
/// program of the plugin's agent, the host finds and runs the program that the
/// person set under that name, with the variables of the agent (D-0085). The
/// person's arguments are for sessions, and stay out of these runs (D-0105).
///
/// During a call of the driver, the plugin reaches no program, because a
/// driver does no I/O (D-0080).
#[derive(Debug, Clone)]
pub struct ProgramAccess {
	named: BTreeSet<String>,
	agent: Option<AgentProgram>,
	environment: Arc<HostEnvironment>,
	declared: bool,
	available: bool,
}

impl ProgramAccess {
	/// Gives access to the programs in `named`.
	pub fn new(named: impl IntoIterator<Item = impl Into<String>>, environment: Arc<HostEnvironment>) -> Self {
		return Self {
			named: named.into_iter().map(Into::into).collect(),
			agent: None,
			environment,
			declared: true,
			available: true,
		};
	}

	/// Whether the manifest declares the `programs` interface. The runner always has
	/// it, and without the declaration `find` finds nothing and `run` runs nothing.
	pub(super) const fn set_declared(&mut self, declared: bool) {
		self.declared = declared;
	}

	/// Whether the plugin reaches its programs in the calls that follow. When
	/// they are not available, `find` finds nothing and `run` fails as for a
	/// program that the manifest does not name.
	pub(super) const fn set_available(&mut self, available: bool) {
		self.available = available;
	}

	/// Runs `agent` when the plugin asks for the program of its agent. The
	/// plugin still cannot ask for the program that runs by its own name. The
	/// settings of a plugin can change between two calls of one instance, and
	/// the program with them.
	pub(super) fn set_agent(&mut self, agent: Option<AgentProgram>) {
		self.agent = agent;
	}

	/// Whether the plugin reaches `name` in the call that runs, through one of the
	/// interfaces that its manifest declares.
	pub(super) fn is_reachable(&self, name: &str) -> bool {
		return self.available && self.named.contains(name);
	}

	/// The program `name` as it runs beside the plugin, when the plugin reaches it. It
	/// still needs its folder.
	pub(super) fn background_command(&self, name: &str, arguments: Vec<String>) -> Option<Command> {
		let mut command = Command::new(self.locate(name)?);
		command.args(arguments).stdout(Stdio::piped()).stderr(Stdio::piped());

		set_environment(&mut command, |variable| return self.environment.variables().get(variable));

		if let Some(agent) = self.agent_program(name) {
			command.envs(&agent.environment);
		}

		return Some(command);
	}

	/// The program of the agent, when `name` is its name in the manifest.
	fn agent_program(&self, name: &str) -> Option<&AgentProgram> {
		return self.agent.as_ref().filter(|agent| return agent.name == name);
	}

	fn locate(&self, name: &str) -> Option<PathBuf> {
		if !self.is_reachable(name) {
			return None;
		}

		let program = self.agent_program(name).map_or(name, |agent| return agent.program.as_str());

		return self.environment.find_program(program);
	}
}

/// The program of a plugin's agent as the plugin runs it, with the standard
/// settings of the agent applied (D-0085).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProgram {
	/// The name of the program in the manifest, which the plugin asks for.
	pub name: String,

	/// The program that runs under that name: a path, or a name that the host
	/// searches on its PATH.
	pub program: String,

	/// The variables of the agent, which the program gets on top of the PATH.
	pub environment: BTreeMap<String, String>,
}

impl Host for ProgramAccess {
	async fn find(&mut self, name: String) -> Option<String> {
		return self
			.locate(&name)
			.filter(|_| return self.declared)
			.map(|path| return path.to_string_lossy().into_owned());
	}

	/// The program runs in a process group of its own. At its limits, and when
	/// the host drops the call at the limit by the clock, the host ends every
	/// process of the group, including the ones it started in the background.
	async fn run(&mut self, name: String, arguments: Vec<String>, limits: Limits) -> Result<Output, Failure> {
		if !self.declared || !self.is_reachable(&name) {
			return Err(Failure::NotDeclared);
		}

		let program = self.locate(&name).ok_or(Failure::NotFound)?;

		let mut command = Command::new(program);
		command
			.args(arguments)
			.env_clear()
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());

		// The filtered environment of D-0034: the program finds its own helpers on the PATH and nothing else.
		if let Some(path) = self.environment.variables().get("PATH") {
			command.env("PATH", path);
		}

		if let Some(agent) = self.agent_program(&name) {
			command.envs(&agent.environment);
		}

		let limits = RunLimits {
			timeout: Duration::from_millis(u64::from(limits.timeout_milliseconds)),
			output_bytes: limits.output_bytes as usize,
		};

		let completed = run(command, limits).await.map_err(|failure| {
			return match failure {
				RunFailure::TimedOut => Failure::TimedOut,
				RunFailure::OutputTooLarge => Failure::OutputTooLarge,
				RunFailure::Spawn(_) | RunFailure::Wait(_) => Failure::NotFound,
			};
		})?;

		return Ok(Output {
			exit_code: completed.status.code().unwrap_or(-1),
			standard_output: String::from_utf8_lossy(&completed.standard_output).into_owned(),
			standard_error: String::from_utf8_lossy(&completed.standard_error).into_owned(),
		});
	}
}
