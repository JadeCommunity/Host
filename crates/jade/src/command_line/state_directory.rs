use super::NoStateDirectory;
use clap::Args;
use jade_protocol::location::default_state_directory;
use std::env;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// The environment variable that names the state directory when
/// `--state-directory` does not. The shell of a checkout sets it, so that a
/// command there leaves the host of the person alone (D-0146).
pub const STATE_DIRECTORY_VARIABLE: &str = "JADE_STATE_DIRECTORY";

/// Which state directory a command works on.
#[derive(Debug, Args, Clone, Default, PartialEq, Eq)]
pub struct StateDirectoryArguments {
	/// The state directory, which holds the socket.
	#[arg(
		long,
		value_name = "DIRECTORY",
		help = "The state directory, which holds the socket [default: $JADE_STATE_DIRECTORY, or $XDG_STATE_HOME/jade, or ~/.local/state/jade]"
	)]
	pub state_directory: Option<PathBuf>,
}

impl StateDirectoryArguments {
	/// The path that was asked for, the one of [`STATE_DIRECTORY_VARIABLE`], or
	/// the default one, in this order.
	///
	/// # Errors
	///
	/// Fails when nothing names one and the default cannot be found, because
	/// neither `XDG_STATE_HOME` nor `HOME` is usable.
	pub fn resolve(&self) -> Result<ChosenStateDirectory, NoStateDirectory> {
		return self
			.choose(env::var_os(STATE_DIRECTORY_VARIABLE), default_state_directory)
			.ok_or(NoStateDirectory);
	}

	/// Like [`resolve`](Self::resolve), with the value of the variable and the
	/// default given by the caller. A variable that is empty names none, as in
	/// the application.
	pub(super) fn choose(
		&self,
		variable: Option<OsString>,
		default: impl FnOnce() -> Option<PathBuf>,
	) -> Option<ChosenStateDirectory> {
		if let Some(path) = &self.state_directory {
			return Some(ChosenStateDirectory { path: path.clone(), source: StateDirectorySource::Parameter });
		}

		if let Some(path) = variable.filter(|path| return !path.is_empty()) {
			return Some(ChosenStateDirectory { path: path.into(), source: StateDirectorySource::Variable });
		}

		return default().map(|path| return ChosenStateDirectory { path, source: StateDirectorySource::Default });
	}
}

/// The state directory of a command, and what named it. It shows as both, so
/// that a person sees which host a command is about to end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenStateDirectory {
	pub path: PathBuf,
	pub source: StateDirectorySource,
}

impl fmt::Display for ChosenStateDirectory {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let source = match self.source {
			StateDirectorySource::Parameter => "from --state-directory",
			StateDirectorySource::Variable => "from JADE_STATE_DIRECTORY",
			StateDirectorySource::Default => "the default one",
		};

		return write!(formatter, "{} ({source})", self.path.display());
	}
}

/// What named the state directory of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateDirectorySource {
	/// `--state-directory`.
	Parameter,

	/// [`STATE_DIRECTORY_VARIABLE`].
	Variable,

	/// Nothing did, so it is the default one, of the installed application.
	Default,
}
