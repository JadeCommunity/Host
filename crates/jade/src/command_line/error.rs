use jade_host::configuration::ConfigurationError;
use jade_host::plugin::PluginHostError;
use jade_host::session_store::StoreError;
use jade_host::socket::SocketError;
use jade_host::state::StateError;
use jade_protocol::ErrorObject;
use rustix::process::Pid;
use std::io;
use std::path::PathBuf;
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

	/// The host got the signal to stop, and still holds the lock of the state
	/// directory at the limit.
	#[error("the host (process {process}) did not stop within {seconds} seconds")]
	StillRunning { process: Pid, seconds: u64 },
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

	#[error("the host answered something that is not valid: {0}")]
	InvalidAnswer(String),

	#[error("the host refused the request: {0}")]
	Refused(#[from] ErrorObject),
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
