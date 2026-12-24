use jade_host::configuration::ConfigurationError;
use jade_host::plugin::PluginHostError;
use jade_host::session_store::StoreError;
use jade_host::socket::SocketError;
use jade_host::state::StateError;
use jade_protocol::ErrorObject;
use jade_protocol::HostSessions;
use rustix::process::Pid;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use thiserror::Error;

/// Why a command did not do what it was asked.
#[derive(Debug, Error)]
pub enum CommandLineError {
	#[error(transparent)]
	Serve(#[from] ServeError),

	#[error(transparent)]
	Status(#[from] StatusError),

	#[error(transparent)]
	Stop(#[from] StopError),

	#[error(transparent)]
	Restart(#[from] RestartError),
}

impl CommandLineError {
	/// No host runs for the state directory.
	const NO_HOST: u8 = 3;

	/// The host goes on, because its end could end work.
	const HOST_GOES_ON: u8 = 4;

	/// The exit code of the command, by which a script tells what it can go on
	/// from. Every other failure is 1, and clap ends with 2 when it cannot read
	/// the arguments.
	pub fn exit_code(&self) -> ExitCode {
		return match self {
			Self::Status(StatusError::NoHost { .. }) | Self::Stop(StopError::NoHost { .. }) => {
				ExitCode::from(Self::NO_HOST)
			}
			Self::Stop(StopError::Host(error)) | Self::Restart(RestartError::Host(error)) if error.left_running() => {
				ExitCode::from(Self::HOST_GOES_ON)
			}
			_ => ExitCode::FAILURE,
		};
	}
}

/// Why `jade serve` stopped before it ran, or while it ran.
#[derive(Debug, Error)]
pub enum ServeError {
	/// No state directory was given, and the default one cannot be found.
	#[error("no state directory: set --state-directory, JADE_STATE_DIRECTORY, XDG_STATE_HOME or HOME")]
	NoStateDirectory,

	#[error("the configuration: {0}")]
	Configuration(#[from] ConfigurationError),

	#[error("the state directory: {0}")]
	State(#[from] StateError),

	/// A host that is running listens on the socket of this state directory.
	#[error("a host is already running for the state directory {} and listens on {}", state_directory.display(), socket.display())]
	AlreadyRunning { state_directory: PathBuf, socket: PathBuf },

	#[error("the socket: {0}")]
	Socket(#[from] SocketError),

	#[error("the plugins: {0}")]
	Plugins(#[from] PluginHostError),

	#[error("cannot open the log of the plugins: {0}")]
	PluginLog(#[source] io::Error),

	#[error("the sessions: {0}")]
	Sessions(#[from] StoreError),

	#[error("cannot load the plugins: {0}")]
	Start(#[from] tokio::task::JoinError),

	#[error("cannot watch for the signals that end the host: {0}")]
	Signals(#[source] io::Error),

	#[error("the socket stopped accepting connections: {0}")]
	Accept(#[source] io::Error),
}

/// Why a command could not reach the host of a state directory, or stop it.
#[derive(Debug, Error)]
pub enum HostError {
	#[error("the state directory: {0}")]
	State(#[from] StateError),

	#[error("cannot talk to the host on {}: {source}", socket.display())]
	Connection {
		socket: PathBuf,
		#[source]
		source: io::Error,
	},

	#[error("the host on {} did not answer within {seconds} seconds", socket.display())]
	TimedOut { socket: PathBuf, seconds: u64 },

	/// The operating system did not say which process is at the other end of
	/// the socket.
	#[error("cannot tell which process listens on {}", socket.display())]
	UnknownProcess { socket: PathBuf },

	#[error("cannot send the signal to stop to the host (process {process}): {source}")]
	Signal {
		process: Pid,
		#[source]
		source: io::Error,
	},

	/// Sessions have work, which the command was not asked to end.
	#[error("{sessions}, so the host goes on. With --force it stops, and that work ends")]
	Working { sessions: HostSessions },

	/// The host did not say whether a session has work.
	#[error(
		"the host goes on, because it did not say whether a session works: {reason}. With --force it stops, and any work ends"
	)]
	Undecided { reason: String },

	/// The host was told to stop, and still holds the lock of the state
	/// directory at the limit.
	#[error("the host (process {process}) did not stop within {seconds} seconds")]
	StillRunning { process: Pid, seconds: u64 },
}

impl HostError {
	/// Whether the command left the host running on purpose.
	const fn left_running(&self) -> bool {
		return matches!(self, Self::Working { .. } | Self::Undecided { .. });
	}
}

/// Why a request to the host has no result.
#[derive(Debug, Error)]
pub enum RequestError {
	/// The host closed the connection before it answered.
	#[error("the host closed the connection before it answered")]
	Closed,

	#[error("the host answered something that is not valid: {0}")]
	Invalid(String),

	#[error("the host refused the request: {0}")]
	Refused(ErrorObject),
}

/// Why `jade status` could not say what the host is doing.
#[derive(Debug, Error)]
pub enum StatusError {
	/// No state directory was given, and the default one cannot be found.
	#[error("no state directory: set --state-directory, JADE_STATE_DIRECTORY, XDG_STATE_HOME or HOME")]
	NoStateDirectory,

	/// Nothing listens on the socket of the state directory.
	#[error("no host runs for the state directory {} (nothing listens on {})", state_directory.display(), socket.display())]
	NoHost { state_directory: PathBuf, socket: PathBuf },

	#[error(transparent)]
	Host(#[from] HostError),

	#[error(transparent)]
	Request(#[from] RequestError),
}

/// Why `jade stop` did not stop the host.
#[derive(Debug, Error)]
pub enum StopError {
	/// No state directory was given, and the default one cannot be found.
	#[error("no state directory: set --state-directory, JADE_STATE_DIRECTORY, XDG_STATE_HOME or HOME")]
	NoStateDirectory,

	/// Nothing listens on the socket of the state directory.
	#[error("no host runs for the state directory {} (nothing listens on {})", state_directory.display(), socket.display())]
	NoHost { state_directory: PathBuf, socket: PathBuf },

	#[error(transparent)]
	Host(#[from] HostError),
}

/// Why `jade restart` did not leave a host that answers.
#[derive(Debug, Error)]
pub enum RestartError {
	/// No state directory was given, and the default one cannot be found.
	#[error("no state directory: set --state-directory, JADE_STATE_DIRECTORY, XDG_STATE_HOME or HOME")]
	NoStateDirectory,

	#[error(transparent)]
	Host(#[from] HostError),

	#[error("cannot find the jade program to start: {0}")]
	Program(#[source] io::Error),

	#[error("cannot open the log file {}: {source}", path.display())]
	Log {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	#[error("cannot start {}: {source}", program.display())]
	Start {
		program: PathBuf,
		#[source]
		source: io::Error,
	},

	#[error("cannot wait for the new host: {0}")]
	Wait(#[source] io::Error),

	/// The host that the command started ended, and no other host answers.
	#[error("the new host did not start (log: {}):\n{reason}", log.display())]
	NotStarted { reason: String, log: PathBuf },

	/// The new host did not answer `host/status`.
	#[error(transparent)]
	Status(#[from] StatusError),
}
