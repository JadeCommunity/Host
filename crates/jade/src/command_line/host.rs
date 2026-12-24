//! Finding the host of a state directory, and stopping it, for the commands
//! that talk to a running host.

use super::ChosenStateDirectory;
use super::HostError;
use jade_host::state::HostLock;
use jade_protocol::location::socket_path_in;
use rustix::process::Pid;
use rustix::process::Signal;
use rustix::process::kill_process;
use std::io;
use std::io::ErrorKind;
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::time::Instant;
use tokio::time::sleep;

/// How long the host has to answer. A host that is still loading its plugins
/// answers once it serves, and loading takes a few seconds.
pub(super) const PATIENCE: Duration = Duration::from_secs(30);

/// How long a host has to stop after the signal. It needs at most the grace
/// that its agents get to end, and two seconds more.
const STOP_LIMIT: Duration = Duration::from_secs(30);

/// How long to wait before looking again for a host that is starting or
/// stopping.
pub(super) const RETRY_INTERVAL: Duration = Duration::from_millis(50);

/// The host of a state directory, as a command finds it.
pub(super) enum Host {
	/// Nothing listens on the socket, and no process holds the lock of the
	/// state directory.
	Absent,

	/// A host listens on the socket.
	Serving {
		connection: UnixStream,

		/// The process at the other end of the connection.
		process: Pid,
	},
}

/// Connects to the host of a state directory.
///
/// A host takes the lock of the state directory before it binds the socket.
/// While the lock is held and nothing listens yet, the host is starting, so
/// this waits for it and ends only at the limit of the caller.
pub(super) async fn find(state_directory: &Path) -> Result<Host, HostError> {
	let socket = socket_path_in(state_directory);
	let mut announced = false;

	loop {
		if let Some(connection) = connect(&socket).await? {
			let process = process_behind(&connection, &socket)?;

			return Ok(Host::Serving { connection, process });
		}

		if !HostLock::is_held(state_directory)? {
			return Ok(Host::Absent);
		}

		if !announced {
			announced = true;
			let _ = writeln!(
				io::stderr().lock(),
				"jade: the host for the state directory {} is starting; waiting for it",
				state_directory.display()
			);
		}

		sleep(RETRY_INTERVAL).await;
	}
}

/// Connects to the socket. Returns `None` when there is no socket file, or
/// nothing listens on it.
pub(super) async fn connect(socket: &Path) -> Result<Option<UnixStream>, HostError> {
	return match UnixStream::connect(socket).await {
		Ok(connection) => Ok(Some(connection)),
		Err(source) if matches!(source.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => Ok(None),
		Err(source) => Err(HostError::Connection { socket: socket.to_path_buf(), source }),
	};
}

/// Says on the standard error which state directory it means, sends the host
/// `SIGTERM`, which stops it as D-0042 says, waits until it released the lock of
/// the state directory, and says so on the standard output. The host releases the lock last, after its agents ended and its
/// socket file is gone.
///
/// This never sends `SIGKILL`: the agents run in process groups of their
/// own, so they would outlive a host that was killed.
pub(super) async fn stop(state_directory: &ChosenStateDirectory, process: Pid) -> Result<(), HostError> {
	announce(state_directory);

	kill_process(process, Signal::TERM).map_err(|error| return HostError::Signal { process, source: error.into() })?;

	let deadline = Instant::now() + STOP_LIMIT;

	while HostLock::is_held(&state_directory.path)? {
		if Instant::now() >= deadline {
			return Err(HostError::StillRunning { process, seconds: STOP_LIMIT.as_secs() });
		}

		sleep(RETRY_INTERVAL).await;
	}

	// The host stopped, which a failed write of this line does not change.
	let _ = writeln!(io::stdout().lock(), "Stopped the host (process {process}).");

	return Ok(());
}

/// Says which host is about to end, before it does.
fn announce(state_directory: &ChosenStateDirectory) {
	let _ = writeln!(io::stderr().lock(), "jade: stopping the host of the state directory {state_directory}");
}

/// The process that listens on the socket, from the credentials that the
/// operating system keeps for the connection.
fn process_behind(connection: &UnixStream, socket: &Path) -> Result<Pid, HostError> {
	let credentials = connection
		.peer_cred()
		.map_err(|source| return HostError::Connection { socket: socket.to_path_buf(), source })?;

	return credentials
		.pid()
		.and_then(Pid::from_raw)
		.ok_or_else(|| return HostError::UnknownProcess { socket: socket.to_path_buf() });
}
