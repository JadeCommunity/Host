use super::RunFailure;
use super::RunLimits;
use super::run;
use crate::test_support::assert_gone;
use crate::test_support::background_process;
use crate::test_support::start_background_process;
use std::error::Error;
use std::io;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe;
use tokio::process::Command;
use tokio::task::JoinSet;
use tokio::time::timeout;

type TestResult = Result<(), Box<dyn Error>>;

/// A test that waits on a process fails after this long instead of hanging.
const TEST_LIMIT: Duration = Duration::from_secs(60);

fn script(body: &str) -> Command {
	let mut command = Command::new("sh");
	command.args(["-c", body]).stdout(Stdio::piped()).stderr(Stdio::piped());

	return command;
}

fn limits(timeout_milliseconds: u64, output_bytes: usize) -> RunLimits {
	return RunLimits { timeout: Duration::from_millis(timeout_milliseconds), output_bytes };
}

#[tokio::test]
async fn a_program_that_ends_returns_its_output_and_status() -> TestResult {
	let completed = timeout(TEST_LIMIT, run(script("echo out; echo error >&2; exit 3"), limits(5000, 1024))).await??;

	assert_eq!(completed.status.code(), Some(3));
	assert_eq!(completed.standard_output, b"out\n");
	assert_eq!(completed.standard_error, b"error\n");

	return Ok(());
}

#[tokio::test]
async fn a_stream_that_is_not_piped_comes_back_empty() -> TestResult {
	let mut command = script("echo out; echo error >&2");
	command.stderr(Stdio::null());

	let completed = timeout(TEST_LIMIT, run(command, limits(5000, 1024))).await??;

	assert_eq!(completed.standard_error, b"");

	return Ok(());
}

#[tokio::test]
async fn a_program_that_does_not_exist_fails_to_start() {
	let result = run(Command::new("/nonexistent/program"), limits(5000, 1024)).await;

	assert!(matches!(result, Err(RunFailure::Spawn(_))));
}

#[tokio::test]
async fn a_background_process_ends_at_the_time_limit() -> TestResult {
	return ends_at_the_time_limit("sleep 60 & echo started >&2; wait").await;
}

#[tokio::test]
async fn a_background_process_that_holds_the_output_ends_at_the_time_limit() -> TestResult {
	return ends_at_the_time_limit("sleep 60 & echo started >&2").await;
}

/// Lets the time limit of `body` pass once its background process runs, however
/// long the machine takes to start that.
async fn ends_at_the_time_limit(body: &str) -> TestResult {
	let limit = Duration::from_hours(1);
	let (mut processes, standard_error) = Processes::watch()?;
	let mut command = script(body);
	command.stderr(standard_error);

	let mut call = Box::pin(run(command, RunLimits { timeout: limit, output_bytes: 1024 }));

	tokio::select! {
		result = &mut call => return Err(format!("the call ended before its limit: {result:?}").into()),
		started = processes.started() => started?,
	}

	tokio::time::pause();
	tokio::time::advance(limit).await;

	let result = call.await;

	tokio::time::resume();

	assert!(matches!(result, Err(RunFailure::TimedOut)), "{result:?}");

	return processes.ended().await;
}

#[tokio::test]
async fn a_background_process_ends_at_the_output_limit() -> TestResult {
	let folder = tempfile::tempdir()?;
	let file = folder.path().join("background");

	let body = format!("{}; yes", start_background_process(&file));
	let result = timeout(TEST_LIMIT, run(script(&body), limits(30_000, 64))).await?;

	assert!(matches!(result, Err(RunFailure::OutputTooLarge)));
	assert_gone(background_process(&file));

	return Ok(());
}

#[tokio::test]
async fn a_dropped_call_ends_the_group() -> TestResult {
	let (mut processes, standard_error) = Processes::watch()?;
	let mut command = script("sleep 60 & echo started >&2; wait");
	command.stderr(standard_error);

	let mut call = Box::pin(run(command, limits(30_000, 1024)));

	tokio::select! {
		result = &mut call => return Err(format!("the call ended by itself: {result:?}").into()),
		started = processes.started() => started?,
	}

	drop(call);

	return processes.ended().await;
}

/// macOS does not tell a process of the signal for its group while another one is
/// starting it (T-0206). So the calls end at many moments while the shell starts
/// its background processes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_process_is_left_of_a_group_that_ends_while_it_starts_another() -> TestResult {
	let (mut processes, standard_error) = Processes::watch()?;
	let mut calls = JoinSet::new();

	for moment in 0..200 {
		let mut command = script("sleep 63 & sleep 63 & sleep 63 & wait");
		command.stderr(standard_error.try_clone()?);

		calls.spawn(run(command, RunLimits { timeout: Duration::from_micros(moment * 200), output_bytes: 1024 }));

		if calls.len() == 8 {
			calls.join_next().await;
		}
	}

	drop(standard_error);
	calls.join_all().await;

	return processes.ended().await;
}

/// The processes of a script, which hold the end of a pipe open for as long as one
/// of them lives.
struct Processes {
	output: pipe::Receiver,
}

impl Processes {
	/// Returns the end of the pipe that the processes hold, for a stream of theirs
	/// that the call does not collect.
	fn watch() -> io::Result<(Self, io::PipeWriter)> {
		let (reader, writer) = io::pipe()?;

		return Ok((Self { output: pipe::Receiver::from_owned_fd(reader.into())? }, writer));
	}

	/// Waits until the script wrote something.
	async fn started(&mut self) -> TestResult {
		timeout(TEST_LIMIT, self.output.read_u8()).await??;

		return Ok(());
	}

	/// Waits until none of them is left.
	async fn ended(&mut self) -> TestResult {
		timeout(TEST_LIMIT, self.output.read_to_end(&mut Vec::new()))
			.await
			.map_err(|_| return "a process of the group still runs")??;

		return Ok(());
	}
}
