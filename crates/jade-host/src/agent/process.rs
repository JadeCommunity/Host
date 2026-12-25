use super::identity::AgentIdentity;
use super::output::Line;
use super::output::LineReader;
use super::standard_error::StandardErrorTail;
use crate::environment::HostEnvironment;
use crate::plugin::AgentLaunch;
use crate::plugin::Availability;
use crate::process::Group;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Child;
use tokio::process::ChildStdin;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// The longest line of output that the host passes to a driver, in bytes. A
/// plugin could not hold a longer one within its memory limit (D-0034).
pub(super) const OUTPUT_LINE_BYTES: usize = 16 * 1024 * 1024;

/// How many lines of output wait for the driver. When the driver falls behind,
/// the host stops reading and the agent waits to write.
const WAITING_LINES: usize = 64;

/// The process of an agent, in a process group of its own, with its streams.
///
/// Dropping it kills every process of the group.
pub(super) struct AgentProcess {
	/// The agent's program.
	pub child: Child,

	/// The lines of the standard output, in order. The channel closes at the
	/// end of the output.
	pub output: mpsc::Receiver<Line>,

	/// The queue of the standard input. Nothing once the host closed it.
	input: Option<mpsc::UnboundedSender<Vec<u8>>>,
	standard_error: StandardErrorTail,
	tasks: [JoinHandle<()>; 3],

	// Declared last, so the group is killed after the streams close.
	group: Group,
}

impl AgentProcess {
	/// Starts `launch` in `folder`, with the host's environment under the
	/// variables of the launch (D-0043), and with `identity` for an agent that can
	/// ask the host something (T-0200).
	///
	/// # Errors
	///
	/// Fails when the program is not there or cannot start.
	pub(super) fn spawn(
		launch: &AgentLaunch,
		folder: &Path,
		environment: &HostEnvironment,
		identity: Option<AgentIdentity>,
	) -> io::Result<Self> {
		let program = match launch.availability(environment) {
			Availability::Found(path) => path,
			Availability::Missing { .. } => {
				return Err(io::Error::new(
					io::ErrorKind::NotFound,
					format!("the program {} is not on the host's PATH", launch.program),
				));
			}
		};

		let mut command = Command::new(program);
		command
			.args(&launch.arguments)
			.env_clear()
			.envs(environment.variables())
			.envs(&launch.environment)
			.current_dir(folder)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.process_group(0)
			.kill_on_drop(true);

		AgentIdentity::give_to(identity.as_ref(), &mut command);

		let mut child = command.spawn()?;
		let group = Group::of(&child);

		let standard_input = child.stdin.take().ok_or_else(|| return missing_stream("input"))?;
		let standard_output = child.stdout.take().ok_or_else(|| return missing_stream("output"))?;
		let standard_error_stream = child.stderr.take().ok_or_else(|| return missing_stream("error"))?;

		let (input, inputs) = mpsc::unbounded_channel();
		let (lines, output) = mpsc::channel(WAITING_LINES);
		let standard_error = StandardErrorTail::default();

		let tasks = [
			tokio::spawn(write_input(standard_input, inputs)),
			tokio::spawn(read_output(LineReader::new(standard_output, OUTPUT_LINE_BYTES), lines, identity.clone())),
			tokio::spawn(standard_error.clone().read(standard_error_stream, identity)),
		];

		return Ok(Self { child, output, input: Some(input), standard_error, tasks, group });
	}

	/// Queues `bytes` for the agent's standard input. Bytes for an agent that
	/// closed its input are lost, and its end comes as an exit, and so are bytes
	/// after [`close_input`](Self::close_input).
	pub(super) fn write(&self, bytes: Vec<u8>) {
		if let Some(input) = &self.input {
			let _ = input.send(bytes);
		}
	}

	/// Closes the agent's standard input once the bytes queued so far are
	/// written, so that an agent that reads to the end of its input ends.
	pub(super) fn close_input(&mut self) {
		self.input = None;
	}

	/// Asks every process of the group to end.
	pub(super) fn terminate(&self) {
		self.group.terminate();
	}

	/// Kills every process of the group.
	pub(super) fn kill(&self) {
		self.group.kill();
	}

	/// Waits until the standard error ends, for at most `limit`, and returns
	/// its last lines.
	pub(super) async fn standard_error_lines(&mut self, limit: Duration) -> Vec<String> {
		let [_, _, reader] = &mut self.tasks;
		let _ = timeout(limit, reader).await;

		return self.standard_error.lines();
	}
}

impl Drop for AgentProcess {
	fn drop(&mut self) {
		// A process outside the group can hold a stream open, so the tasks do
		// not wait for it.
		for task in &self.tasks {
			task.abort();
		}
	}
}

fn missing_stream(name: &str) -> io::Error {
	return io::Error::other(format!("the standard {name} of the agent is not piped"));
}

/// Writes the queued bytes to the agent, in order, until the queue closes or
/// the agent closes its input.
async fn write_input(mut standard_input: ChildStdin, mut inputs: mpsc::UnboundedReceiver<Vec<u8>>) {
	while let Some(bytes) = inputs.recv().await {
		if standard_input.write_all(&bytes).await.is_err() || standard_input.flush().await.is_err() {
			return;
		}
	}
}

/// Sends the lines of the agent's output until it ends or nobody reads them.
async fn read_output<R>(mut reader: LineReader<R>, lines: mpsc::Sender<Line>, identity: Option<AgentIdentity>)
where
	R: tokio::io::AsyncRead + Unpin,
{
	while let Some(mut line) = reader.next_line().await {
		if let Some(identity) = &identity {
			identity.hide_in(&mut line.text);
		}

		if lines.send(line).await.is_err() {
			return;
		}
	}
}
