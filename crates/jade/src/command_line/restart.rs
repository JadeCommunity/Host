use super::HostError;
use super::RestartArguments;
use super::RestartError;
use super::ServeArguments;
use super::StatusError;
use super::StatusReport;
use super::host;
use super::host::Host;
use super::host::PATIENCE;
use super::host::RETRY_INTERVAL;
use super::status;
use jade_protocol::HostStatusResult;
use jade_protocol::location::host_log_path_in;
use jade_protocol::location::socket_path_in;
use std::env;
use std::fs::DirBuilder;
use std::fs::File;
use std::fs::OpenOptions;
use std::io;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;
use tokio::time::sleep;
use tokio::time::timeout;

/// The mode of the folders of the log, which are private to the person, as the
/// state directory is.
const DIRECTORY_MODE: u32 = 0o700;

const FILE_MODE: u32 = 0o600;

/// Stops the host of a state directory when one runs, then starts another in
/// the background, which outlives this command (D-0042, D-0086), and prints
/// what the new host says about itself.
///
/// The new host runs the `jade` program of this command, so after a rebuild or
/// an update it is the new one. Like a host that the application starts, it
/// leads a process group of its own, reads nothing, and appends its output to
/// the log of the state directory.
///
/// While a session has work and nothing says to end it, the host goes on and
/// no other starts (T-0158).
pub(super) async fn restart(arguments: &RestartArguments) -> Result<(), RestartError> {
	let chosen = arguments.serve.state.resolve().ok_or(RestartError::NoStateDirectory)?;
	let state_directory = &chosen.path;
	let socket = socket_path_in(state_directory);
	let timed_out = |_| return HostError::TimedOut { socket: socket.clone(), seconds: PATIENCE.as_secs() };

	let found = timeout(PATIENCE, host::find(state_directory)).await.map_err(timed_out)??;

	if let Host::Serving { connection, process } = found {
		host::stop(&chosen, connection, process, arguments.ending).await?;
	}

	let log = Log::open(state_directory)?;
	let mut child = start(&arguments.serve, state_directory, &log)?;

	let status = timeout(PATIENCE, answer(state_directory, &mut child, &log))
		.await
		.map_err(timed_out)??;

	// The new host runs, which a failed write of its report does not change.
	let _ = io::stdout().lock().write_all(StatusReport(&status).to_string().as_bytes());

	return Ok(());
}

/// Starts `jade serve` for the state directory, detached from this command.
fn start(arguments: &ServeArguments, state_directory: &Path, log: &Log) -> Result<Child, RestartError> {
	let program = env::current_exe().map_err(RestartError::Program)?;
	let mut command = Command::new(&program);

	command.arg("serve").arg("--state-directory").arg(state_directory);

	if let Some(configuration) = &arguments.configuration {
		command.arg("--config").arg(configuration);
	}

	// The host must not hold the pipes of this command, or a caller that reads
	// them to their end would wait as long as the host runs.
	command
		.stdin(Stdio::null())
		.stdout(log.output()?)
		.stderr(log.output()?)
		.process_group(0);

	return command.spawn().map_err(|source| return RestartError::Start { program, source });
}

/// Waits until a host answers on the socket of the state directory, and asks
/// it what it is doing.
///
/// Looking at the lock of the state directory can make a host that takes it
/// at that instant stop, so this looks only at the socket while the new host
/// runs. Once the new host has ended, another host may hold the lock, because
/// a program such as the application started it at the same moment. That host
/// answers then, which is what the person asked for.
async fn answer(state_directory: &Path, child: &mut Child, log: &Log) -> Result<HostStatusResult, RestartError> {
	let socket = socket_path_in(state_directory);

	let connection = loop {
		if let Some(connection) = host::connect(&socket).await? {
			break connection;
		}

		if let Some(exit) = child.try_wait().map_err(RestartError::Wait)? {
			let Host::Serving { connection, .. } = host::find(state_directory).await? else {
				return Err(RestartError::NotStarted { reason: log.written(exit), log: log.path.clone() });
			};

			break connection;
		}

		sleep(RETRY_INTERVAL).await;
	};

	return Ok(status::ask(connection).await.map_err(StatusError::from)?);
}

/// The log of the state directory, open for the host that this command starts.
struct Log {
	path: PathBuf,
	file: File,

	/// Where the file ended before the host started, so that a failure shows
	/// only what this host wrote.
	start: u64,
}

impl Log {
	/// Opens the log for appending, and creates its folders when they are
	/// missing.
	fn open(state_directory: &Path) -> Result<Self, RestartError> {
		let path = host_log_path_in(state_directory);

		let open = || -> io::Result<(File, u64)> {
			if let Some(folder) = path.parent() {
				DirBuilder::new().recursive(true).mode(DIRECTORY_MODE).create(folder)?;
			}

			let file = OpenOptions::new().create(true).append(true).mode(FILE_MODE).open(&path)?;
			let start = file.metadata()?.len();

			return Ok((file, start));
		};

		return match open() {
			Ok((file, start)) => Ok(Self { path, file, start }),
			Err(source) => Err(RestartError::Log { path, source }),
		};
	}

	/// A handle of the file, for one output of the host.
	fn output(&self) -> Result<Stdio, RestartError> {
		return self
			.file
			.try_clone()
			.map(Stdio::from)
			.map_err(|source| return RestartError::Log { path: self.path.clone(), source });
	}

	/// What the host wrote since the log was opened, or how it exited when it
	/// wrote nothing.
	fn written(&self, exit: ExitStatus) -> String {
		let mut bytes = Vec::new();

		let read = File::open(&self.path).and_then(|mut file| {
			file.seek(SeekFrom::Start(self.start))?;

			return file.read_to_end(&mut bytes);
		});

		let text = String::from_utf8_lossy(&bytes);
		let text = text.trim();

		if read.is_err() || text.is_empty() {
			return format!("it exited ({exit}) and wrote nothing");
		}

		return text.to_owned();
	}
}
