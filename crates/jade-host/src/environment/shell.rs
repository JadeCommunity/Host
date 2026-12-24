use super::CaptureError;
use super::CaptureOptions;
use super::login::login_environment;
use crate::process;
use crate::process::RunFailure;
use crate::process::RunLimits;
use nix::unistd::Uid;
use nix::unistd::User;
use std::collections::BTreeMap;
use std::panic::resume_unwind;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use tokio::process::Command;
use tokio::runtime::Builder;

/// How long the host waits for the login shell by default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// The most the shell may print. An environment is far smaller.
const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

/// Text printed before and after the environment, so that whatever the shell
/// startup files print does not end up in it.
const MARKER: &str = "__JADE_ENVIRONMENT__";

/// The arguments that make a shell run `script` as a login shell. bash, zsh
/// and fish take the same ones.
///
/// The shell also runs interactively (`-i`). Many people set their `PATH` in
/// `.bashrc`, `.zshrc` or an interactive block of `config.fish` (the Homebrew
/// setup is often there), which a login shell alone does not read. The shell
/// has no terminal, so it cannot ask questions.
fn arguments(script: &str) -> Vec<String> {
	return ["-l", "-i", "-c", script].map(str::to_owned).to_vec();
}

fn script() -> String {
	return format!("printf '%s' {MARKER}; env -0; printf '%s' {MARKER}");
}

pub fn capture(
	options: &CaptureOptions,
	service: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, CaptureError> {
	let shell = options
		.shell
		.clone()
		.or_else(account_shell)
		.or_else(|| return service.get("SHELL").map(PathBuf::from))
		.or_else(|| return std::env::var_os("SHELL").map(PathBuf::from))
		.ok_or(CaptureError::NoShell)?;

	let output = run(&shell, &login_environment(&shell, service), options.timeout)?;

	return parse(&output);
}

/// Runs the shell on a runtime of its own, in a thread of its own, so that the
/// capture works whether or not the caller is inside a runtime. The shell runs
/// in a process group that the runner ends at the limits.
///
/// It starts in the home folder, as a new window of the terminal does. A tool
/// that a startup file runs would otherwise read the settings of the folder
/// that the host started in.
fn run(shell: &Path, environment: &BTreeMap<String, String>, timeout: Duration) -> Result<Vec<u8>, CaptureError> {
	let mut command = Command::new(shell);

	command
		.args(arguments(&script()))
		.env_clear()
		.envs(environment)
		.stdout(Stdio::piped())
		.stderr(Stdio::null());

	if let Some(home) = environment.get("HOME").filter(|home| return Path::new(home).is_dir()) {
		command.current_dir(home);
	}

	let limits = RunLimits { timeout, output_bytes: OUTPUT_LIMIT };

	let result = thread::scope(|scope| {
		return scope
			.spawn(|| {
				let runtime = Builder::new_current_thread()
					.enable_all()
					.build()
					.map_err(|error| return RunFailure::Spawn(error))?;

				return runtime.block_on(process::run(command, limits));
			})
			.join()
			.unwrap_or_else(|panic| resume_unwind(panic));
	});

	let completed = result.map_err(|failure| {
		return match failure {
			RunFailure::Spawn(error) | RunFailure::Wait(error) => CaptureError::spawn(shell, &error),
			RunFailure::TimedOut => CaptureError::TimedOut(timeout),
			RunFailure::OutputTooLarge => CaptureError::Malformed,
		};
	})?;

	if !completed.status.success() {
		return Err(CaptureError::failed(completed.status));
	}

	return Ok(completed.standard_output);
}

fn parse(output: &[u8]) -> Result<BTreeMap<String, String>, CaptureError> {
	let marker = MARKER.as_bytes();

	let start = find(output, marker).ok_or(CaptureError::Malformed)? + marker.len();
	let length = rfind(&output[start..], marker).ok_or(CaptureError::Malformed)?;

	let variables: BTreeMap<String, String> = output[start..start + length]
		.split(|byte| return *byte == 0)
		.filter_map(|entry| {
			let text = String::from_utf8_lossy(entry);
			let (name, value) = text.split_once('=')?;

			if name.is_empty() {
				return None;
			}

			return Some((name.to_owned(), value.to_owned()));
		})
		.collect();

	if variables.is_empty() {
		return Err(CaptureError::Malformed);
	}

	return Ok(variables);
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
	return haystack.windows(needle.len()).position(|window| return window == needle);
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
	return haystack.windows(needle.len()).rposition(|window| return window == needle);
}

/// The login shell in the account entry of the current user. It reads the
/// entry and starts no process. A service with an empty `PATH` finds it too.
pub(super) fn account_shell() -> Option<PathBuf> {
	let user = User::from_uid(Uid::current()).ok()??;

	if user.shell.as_os_str().is_empty() {
		return None;
	}

	return Some(user.shell);
}
