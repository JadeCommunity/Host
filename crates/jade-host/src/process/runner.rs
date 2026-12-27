use super::Group;
use super::RunFailure;
use std::process::ExitStatus;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

/// How long a program may run and how much it may print.
#[derive(Debug, Clone, Copy)]
pub struct RunLimits {
	/// The time the program has to end and close its output.
	pub timeout: Duration,

	/// The bytes each of the standard output and the standard error may hold.
	pub output_bytes: usize,
}

/// A program that ended within its limits.
#[derive(Debug)]
pub struct Completed {
	pub status: ExitStatus,
	pub standard_output: Vec<u8>,
	pub standard_error: Vec<u8>,
}

/// Runs `command` in a process group of its own and waits for it to end and
/// for its output.
///
/// The caller sets the environment, the arguments and what to do with the
/// standard output and the standard error. A stream that is not piped is
/// returned empty. The standard input is closed.
///
/// When the call fails or the returned future is dropped, the host kills every
/// process of the group, including the ones that the program left in the
/// background. A background process that holds the output open keeps the call
/// waiting until the time limit.
///
/// # Errors
///
/// Fails when the program cannot start, when it does not end and close its
/// output within `limits.timeout`, and when either stream holds more than
/// `limits.output_bytes`.
pub async fn run(command: Command, limits: RunLimits) -> Result<Completed, RunFailure> {
	let (completed, mut group) = run_in_group(command, limits).await?;

	// Nothing is left running that this call has to end.
	group.release();

	return Ok(completed);
}

/// Runs `command` as [`run`] does, and returns its group too. Dropping that ends
/// what the program left in the background without holding its output.
///
/// # Errors
///
/// Fails as [`run`] does.
pub async fn run_in_group(mut command: Command, limits: RunLimits) -> Result<(Completed, Group), RunFailure> {
	command.stdin(Stdio::null()).process_group(0).kill_on_drop(true);

	let mut child = command.spawn().map_err(RunFailure::Spawn)?;
	let group = Group::of(&child);

	let standard_output = child.stdout.take();
	let standard_error = child.stderr.take();

	let finished = timeout(limits.timeout, async {
		return tokio::try_join!(
			read_limited(standard_output, limits.output_bytes),
			read_limited(standard_error, limits.output_bytes),
			async { return child.wait().await.map_err(RunFailure::Wait) },
		);
	})
	.await
	.map_err(|_| return RunFailure::TimedOut)??;

	let (standard_output, standard_error, status) = finished;

	return Ok((Completed { status, standard_output, standard_error }, group));
}

/// Reads `stream` until it ends. Fails when it holds more than `limit` bytes.
async fn read_limited(stream: Option<impl AsyncRead + Unpin>, limit: usize) -> Result<Vec<u8>, RunFailure> {
	let Some(stream) = stream else {
		return Ok(Vec::new());
	};

	let mut collected = Vec::new();

	// One byte past the limit is enough to know that the output is too large.
	let mut bounded = stream.take(limit as u64 + 1);

	// A read error ends the output, as the end of the stream does.
	let _ = bounded.read_to_end(&mut collected).await;

	if collected.len() > limit {
		return Err(RunFailure::OutputTooLarge);
	}

	return Ok(collected);
}
