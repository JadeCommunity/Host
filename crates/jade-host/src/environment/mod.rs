//! The environment of the host (D-0043).
//!
//! A host that runs as a service starts with almost no `PATH`. At start it runs
//! the login shell of the user's account once and reads the environment the
//! shell builds, so that it finds the agents the person installed. The shell
//! starts as in a new window of the terminal, and not with what the host
//! inherited (T-0158). When the shell fails or takes too long, the host falls
//! back to its own environment.

use crate::configuration::EnvironmentChanges;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub use self::error::CaptureError;
pub use self::shell::DEFAULT_TIMEOUT;

mod error;
mod login;
mod program;
mod shell;

#[cfg(test)]
mod tests;

/// How the host captures the environment of the login shell.
#[derive(Debug, Clone)]
pub struct CaptureOptions {
	/// The shell to run. When `None`, the host asks the user's account, then
	/// reads `SHELL`.
	pub shell: Option<PathBuf>,

	/// How long the shell may take before the host gives up.
	pub timeout: Duration,
}

impl Default for CaptureOptions {
	fn default() -> Self {
		return Self { shell: None, timeout: DEFAULT_TIMEOUT };
	}
}

/// The environment that agent processes and the program lookup use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEnvironment {
	variables: BTreeMap<String, String>,
	fallback: Option<CaptureError>,
}

impl HostEnvironment {
	/// Runs the login shell once, then applies `changes` to what it exports.
	///
	/// This never fails. When the shell cannot be run, exits with an error,
	/// prints no environment or exceeds `options.timeout`, the result holds the
	/// environment of the host process plus `changes`, and
	/// [`fallback`](Self::fallback) says why.
	#[must_use]
	pub fn capture(options: &CaptureOptions, changes: &EnvironmentChanges) -> Self {
		let service = std::env::vars_os()
			.map(|(name, value)| {
				return (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned());
			})
			.collect();

		return Self::capture_with(options, changes, service);
	}

	/// Like [`capture`](Self::capture), with the environment of the service
	/// given by the caller. The shell gets only what belongs to the login
	/// session from it, such as the language and `SSH_AUTH_SOCK`.
	#[must_use]
	pub fn capture_with(
		options: &CaptureOptions,
		changes: &EnvironmentChanges,
		service: BTreeMap<String, String>,
	) -> Self {
		let (mut variables, fallback) = match shell::capture(options, &service) {
			Ok(variables) => (variables, None),
			Err(error) => (service, Some(error)),
		};

		changes.apply(&mut variables);

		return Self { variables, fallback };
	}

	/// The variables an agent process receives.
	#[must_use]
	pub const fn variables(&self) -> &BTreeMap<String, String> {
		return &self.variables;
	}

	/// Why the shell environment was not read, or `None` when it was.
	#[must_use]
	pub const fn fallback(&self) -> Option<&CaptureError> {
		return self.fallback.as_ref();
	}

	/// Whether the host runs with the environment of the service because the
	/// shell failed.
	#[must_use]
	pub const fn is_fallback(&self) -> bool {
		return self.fallback.is_some();
	}

	/// Sets the environment of `command` to exactly these variables.
	pub fn configure<'command>(&self, command: &'command mut Command) -> &'command mut Command {
		return command.env_clear().envs(&self.variables);
	}
}
