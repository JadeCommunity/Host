use super::output::Output;
use crate::process::Group;
use std::io;
use std::io::pipe;
use std::os::fd::OwnedFd;
use std::process::ExitStatus;
use std::process::Stdio;
use std::time::Duration;
use tokio::net::unix::pipe::Receiver;
use tokio::process::Command;
use tokio::sync::oneshot;
use tokio::time::sleep;
use tokio::time::timeout;

/// How long the host still reads what a command printed once its processes ended. One that
/// left the group can hold the output open for as long as it wants.
const LAST_OUTPUT: Duration = Duration::from_secs(1);

/// Why the host ends the command before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
	/// Nobody wants the worktree any more, or not now.
	Unwanted,

	/// The host stops. The next one goes on with the worktree.
	HostStopping,
}

pub type StopSender = oneshot::Sender<Stop>;
pub type StopReceiver = oneshot::Receiver<Stop>;

/// How the host ends a command that runs.
pub fn stop_channel() -> (StopSender, StopReceiver) {
	return oneshot::channel();
}

/// How long a command has.
#[derive(Debug, Clone, Copy)]
pub struct CommandLimits {
	pub duration: Duration,

	/// How long it has to end by itself, after the host asked it to.
	pub grace: Duration,
}

/// How a command ended.
#[derive(Debug)]
pub enum Ending {
	Exited(ExitStatus),
	TimedOut,
	Stopped(Stop),
}

/// Runs `command` to its end, with no input. `output` gets both of its streams, in order.
///
/// Whatever ends it, no process of its group runs after this. A git that is asked to end
/// takes away what it did not finish, so the command gets `SIGTERM` and some time before
/// it is killed.
///
/// # Errors
///
/// Fails when it cannot start.
pub async fn run_command(
	mut command: Command,
	output: Output,
	limits: CommandLimits,
	stop: &mut StopReceiver,
) -> io::Result<Ending> {
	let (reader, writer) = pipe()?;

	command
		.stdin(Stdio::null())
		.stdout(writer.try_clone()?)
		.stderr(writer)
		.process_group(0)
		.kill_on_drop(true);

	let mut child = command.spawn()?;
	let group = Group::of(&child);

	// It holds the other end of the pipe, which would never close.
	drop(command);

	let mut reading = tokio::spawn(output.read(Receiver::from_owned_fd(OwnedFd::from(reader))?));

	let ending = tokio::select! {
		status = child.wait() => Ending::Exited(status?),
		() = sleep(limits.duration) => Ending::TimedOut,
		// Whoever could stop it is gone only with the host.
		stop = stop => Ending::Stopped(stop.unwrap_or(Stop::HostStopping)),
	};

	if !matches!(ending, Ending::Exited(_)) {
		group.terminate();

		let _ = timeout(limits.grace, child.wait()).await;
	}

	drop(group);

	if timeout(LAST_OUTPUT, &mut reading).await.is_err() {
		reading.abort();
	}

	return Ok(ending);
}
