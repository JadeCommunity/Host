use super::HostError;
use super::StopArguments;
use super::host;
use super::host::Host;
use jade_protocol::location::socket_path_in;

/// Stops the host of a state directory (D-0042): its running turns end with
/// the stop reason `hostStopped`, its agents end, and its socket goes.
///
/// The host refuses while a session has work (T-0158). With `--force` the
/// command sends its process `SIGTERM`, as Ctrl-C and `kill` do, which also
/// stops a host built before this command.
pub(super) async fn stop(arguments: &StopArguments) -> Result<(), HostError> {
	let state_directory = arguments.state.resolve()?;
	let found = host::in_time(&state_directory.path, host::find(&state_directory.path)).await??;

	let Host::Serving { connection, process } = found else {
		return Err(HostError::NoHost {
			socket: socket_path_in(&state_directory.path),
			state_directory: state_directory.path,
		});
	};

	return host::stop(&state_directory, connection, process, arguments.ending).await;
}
