use super::HostError;
use super::StopArguments;
use super::StopError;
use super::host;
use super::host::Host;
use super::host::PATIENCE;
use jade_protocol::location::socket_path_in;
use tokio::time::timeout;

/// Stops the host of a state directory (D-0042): its running turns end with
/// the stop reason `hostStopped`, its agents end, and its socket goes.
///
/// The host refuses while a session has work (T-0158). With `--force` the
/// command sends its process `SIGTERM`, as Ctrl-C and `kill` do, which also
/// stops a host built before this command.
pub(super) async fn stop(arguments: &StopArguments) -> Result<(), StopError> {
	let state_directory = arguments.state.resolve().ok_or(StopError::NoStateDirectory)?;
	let socket = socket_path_in(&state_directory.path);

	let found = timeout(PATIENCE, host::find(&state_directory.path))
		.await
		.map_err(|_| return HostError::TimedOut { socket: socket.clone(), seconds: PATIENCE.as_secs() })??;

	let Host::Serving { connection, process } = found else {
		return Err(StopError::NoHost { state_directory: state_directory.path, socket });
	};

	return Ok(host::stop(&state_directory, connection, process, arguments.ending).await?);
}
