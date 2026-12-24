use super::HostError;
use super::RequestError;
use super::StatusArguments;
use super::StatusError;
use super::StatusReport;
use super::host;
use super::host::Host;
use super::host::PATIENCE;
use super::host_client::HostClient;
use jade_protocol::HostStatusResult;
use jade_protocol::location::socket_path_in;
use jade_protocol::method::Empty;
use jade_protocol::method::HostStatus;
use std::io;
use std::io::Write;
use std::path::Path;
use tokio::net::UnixStream;
use tokio::time::timeout;

/// Asks the host of a state directory what it is doing, and prints the answer.
pub(super) async fn status(arguments: &StatusArguments) -> Result<(), StatusError> {
	let state_directory = arguments.state.resolve().ok_or(StatusError::NoStateDirectory)?.path;
	let socket = socket_path_in(&state_directory);

	let status = timeout(PATIENCE, fetch(&state_directory))
		.await
		.map_err(|_| HostError::TimedOut { socket: socket.clone(), seconds: PATIENCE.as_secs() })??;

	let report = render(&status, arguments)?;

	return io::stdout()
		.lock()
		.write_all(report.as_bytes())
		.map_err(|source| HostError::Connection { socket, source }.into());
}

/// Finds the host of the state directory and asks it what it is doing. A host
/// that is starting is waited for.
async fn fetch(state_directory: &Path) -> Result<HostStatusResult, StatusError> {
	let Host::Serving { connection, .. } = host::find(state_directory).await? else {
		return Err(StatusError::NoHost {
			state_directory: state_directory.to_path_buf(),
			socket: socket_path_in(state_directory),
		});
	};

	return Ok(ask(connection).await?);
}

/// Calls `host/status` of the host at the other end of `connection`.
pub(super) async fn ask(connection: UnixStream) -> Result<HostStatusResult, RequestError> {
	return HostClient::open(connection).await?.call::<HostStatus>(&Empty {}).await;
}

/// The answer of the host as the arguments ask for it. The JSON has the names
/// of the protocol.
fn render(status: &HostStatusResult, arguments: &StatusArguments) -> Result<String, RequestError> {
	if !arguments.json {
		return Ok(StatusReport(status).to_string());
	}

	let json = serde_json::to_string(status).map_err(|error| return RequestError::Invalid(error.to_string()))?;

	return Ok(json + "\n");
}
