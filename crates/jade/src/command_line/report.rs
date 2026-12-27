use jade_protocol::HostStatusResult;
use std::fmt;

/// What `jade status` prints about a host.
#[derive(Debug, Clone, Copy)]
pub struct StatusReport<'a>(pub &'a HostStatusResult);

impl fmt::Display for StatusReport<'_> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let status = self.0;

		writeln!(formatter, "Version: {}", status.version)?;
		writeln!(formatter, "State directory: {}", status.state_directory)?;
		writeln!(formatter, "Socket: {}", status.socket)?;

		let environment = match (status.environment_captured, &status.environment_problem) {
			(true, _) => "captured from the login shell".to_owned(),
			(false, Some(problem)) => format!("not captured from the login shell ({problem})"),
			(false, None) => "not captured from the login shell".to_owned(),
		};

		writeln!(formatter, "Environment: {environment}")?;

		match &status.sessions {
			Some(sessions) => writeln!(formatter, "Work: {sessions}")?,
			None => writeln!(formatter, "Work: unknown, because the host is older than this jade")?,
		}

		writeln!(formatter, "Plugins loaded:")?;

		if status.loaded_plugins.is_empty() {
			writeln!(formatter, "  none")?;
		}

		for plugin in &status.loaded_plugins {
			let off = if plugin.off { " (off)" } else { "" };

			writeln!(formatter, "  {} {}{off}", plugin.identifier, plugin.version)?;
		}

		writeln!(formatter, "Plugins not loaded:")?;

		if status.failed_plugins.is_empty() {
			writeln!(formatter, "  none")?;
		}

		for plugin in &status.failed_plugins {
			writeln!(formatter, "  {}: {}", plugin.plugin, plugin.reason)?;
		}

		writeln!(formatter, "Problems in the configuration:")?;

		if status.configuration_problems.is_empty() {
			writeln!(formatter, "  none")?;
		}

		for problem in &status.configuration_problems {
			writeln!(formatter, "  {problem}")?;
		}

		return Ok(());
	}
}
