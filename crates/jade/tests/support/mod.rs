//! What the tests that run the `jade` binary share: a state directory of their
//! own, a host that ends with the test, and a limit on every wait.

use jade_protocol::location::socket_path_in;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use tempfile::TempDir;

/// No command of these tests takes this long, and one that hangs must fail
/// the test and not stop the run.
pub const LIMIT: Duration = Duration::from_secs(120);

/// How long the standard error of a host that exited is read for. A child of
/// the host can keep the pipe open after the host is gone.
const STANDARD_ERROR_LIMIT: Duration = Duration::from_secs(5);

/// A state directory, a configuration folder and the `jade` binary to run. The
/// socket path stays under the 104 bytes of macOS.
pub struct Sandbox {
	pub directory: TempDir,

	/// The binary to run. It is the one that Cargo built unless a test moves it.
	pub executable: PathBuf,

	/// Where the commands run, or the folder of the test process.
	pub working_directory: Option<PathBuf>,
}

impl Sandbox {
	pub fn new() -> Self {
		let directory = tempfile::Builder::new()
			.prefix("jt")
			.tempdir_in("/tmp")
			.expect("a temporary folder");

		fs::create_dir(directory.path().join("plugins")).expect("the folder of the plugins");

		return Self { directory, executable: PathBuf::from(env!("CARGO_BIN_EXE_jade")), working_directory: None };
	}

	pub fn state(&self) -> PathBuf {
		return self.directory.path().join("state");
	}

	/// The folder of the plugins that a test adds to the default ones.
	pub fn plugins(&self) -> PathBuf {
		return self.directory.path().join("plugins");
	}

	pub fn socket(&self) -> PathBuf {
		return socket_path_in(&self.state());
	}

	pub fn command(&self, subcommand: &str) -> Command {
		let mut command = Command::new(&self.executable);

		command
			.arg(subcommand)
			.arg("--state-directory")
			.arg(self.state())
			.env("XDG_CONFIG_HOME", self.directory.path().join("configuration"))
			.env("JADE_TEST_PLUGINS", self.plugins())
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());

		if let Some(directory) = &self.working_directory {
			command.current_dir(directory);
		}

		return command;
	}

	/// Starts `jade serve` and returns at once.
	pub fn spawn_host(&self) -> RunningHost {
		let child = self.command("serve").spawn().expect("jade serve starts");

		return RunningHost { child };
	}

	/// Starts `jade serve` and waits until it answers `jade status`.
	pub fn start_host(&self) -> RunningHost {
		let mut host = self.spawn_host();

		self.wait_until_answering(&mut host);

		return host;
	}

	/// Runs `jade status` until it succeeds, and fails when the host exits or
	/// does not answer within [`LIMIT`]. A status that finds no host yet, or one
	/// that is starting, is not a failure.
	pub fn wait_until_answering(&self, host: &mut RunningHost) {
		let deadline = Instant::now() + LIMIT;

		loop {
			if let Some(status) = host.child.try_wait().expect("the host can be waited for") {
				panic!(
					"the host exited with {status} before it answered status; its standard error: {}",
					host.standard_error()
				);
			}

			let output = self.run("status");

			if output.status.success() {
				return;
			}

			assert!(
				Instant::now() < deadline,
				"the host on {} did not answer status within {LIMIT:?}; the last status said: {}",
				self.socket().display(),
				text(&output.stderr)
			);

			thread::sleep(Duration::from_millis(50));
		}
	}

	pub fn run(&self, subcommand: &str) -> Output {
		return run_within_limit(self.command(subcommand));
	}
}

/// A host that the test started. It ends with the test, even when the test fails.
pub struct RunningHost {
	pub child: Child,
}

impl RunningHost {
	/// What the host wrote on its standard error, read for at most
	/// [`STANDARD_ERROR_LIMIT`]. Call it once the host exited.
	fn standard_error(&mut self) -> String {
		let Some(mut pipe) = self.child.stderr.take() else {
			return "(already read)".to_owned();
		};

		let (sender, receiver) = mpsc::channel();

		thread::spawn(move || {
			let mut bytes = Vec::new();
			let _ = pipe.read_to_end(&mut bytes);
			let _ = sender.send(bytes);
		});

		return receiver.recv_timeout(STANDARD_ERROR_LIMIT).map_or_else(
			|_| format!("(still open after {STANDARD_ERROR_LIMIT:?})"),
			|bytes| text(&bytes).trim_end().to_owned(),
		);
	}
}

impl Drop for RunningHost {
	fn drop(&mut self) {
		let _ = self.child.kill();
		let _ = self.child.wait();
	}
}

pub fn run_within_limit(mut command: Command) -> Output {
	let mut child = command.spawn().expect("the command starts");
	let deadline = Instant::now() + LIMIT;

	loop {
		if child.try_wait().expect("the command can be waited for").is_some() {
			return child.wait_with_output().expect("the output of the command");
		}

		if Instant::now() > deadline {
			child.kill().expect("stopping the command");

			panic!("the command took longer than {LIMIT:?}");
		}

		thread::sleep(Duration::from_millis(50));
	}
}

pub fn text(bytes: &[u8]) -> String {
	return String::from_utf8_lossy(bytes).into_owned();
}
