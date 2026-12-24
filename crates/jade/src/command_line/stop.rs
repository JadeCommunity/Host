use super::HostError;
use super::StateDirectoryArguments;
use super::StopError;
use super::host;
use super::host::Host;
use super::host::PATIENCE;
use jade_protocol::location::socket_path_in;
use tokio::time::timeout;

/// Stops the host of a state directory (D-0042): its running turns end with
/// the stop reason `hostStopped`, its agents end, and its socket goes.
///
/// The command finds the host through its socket and sends its process
/// `SIGTERM`, as Ctrl-C and `kill` do, so that the host has one way to stop
/// and a host built before this command stops too.
pub(super) async fn stop(arguments: &StateDirectoryArguments) -> Result<(), StopError> {
	let state_directory = arguments.resolve().ok_or(StopError::NoStateDirectory)?;
	let socket = socket_path_in(&state_directory.path);

	let found = timeout(PATIENCE, host::find(&state_directory.path))
		.await
		.map_err(|_| return HostError::TimedOut { socket: socket.clone(), seconds: PATIENCE.as_secs() })??;

	let Host::Serving { process, .. } = found else {
		return Err(StopError::NoHost { state_directory: state_directory.path, socket });
	};

	return Ok(host::stop(&state_directory, process).await?);
}
