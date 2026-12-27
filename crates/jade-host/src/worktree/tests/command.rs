use crate::test_support::within;
use crate::worktree::CommandLimits;
use crate::worktree::Output;
use crate::worktree::Stop;
use crate::worktree::command::Ending;
use crate::worktree::command::run_command;
use crate::worktree::stop_channel;
use std::time::Duration;
use tokio::process::Command;

fn shell(text: &str) -> Command {
	let mut command = Command::new("/bin/sh");
	command.args(["-c", text]);

	return command;
}

fn limits(duration: Duration) -> CommandLimits {
	return CommandLimits { duration, grace: Duration::from_millis(200) };
}

#[tokio::test]
async fn both_streams_come_in_their_order_and_the_input_is_empty() {
	let output = Output::default();
	let (_stop, mut receiver) = stop_channel();
	let command = shell("echo one; echo two >&2; cat; echo three; exit 3");

	let ending = within(run_command(command, output.clone(), limits(Duration::from_secs(30)), &mut receiver))
		.await
		.expect("the command starts");

	assert!(matches!(ending, Ending::Exited(status) if status.code() == Some(3)), "{ending:?}");
	assert_eq!(output.text().text, "one\ntwo\nthree\n");
}

/// A process in the background holds the output open, and does not keep the caller waiting.
#[tokio::test]
async fn nothing_of_a_command_goes_on_after_it() {
	let output = Output::default();
	let (_stop, mut receiver) = stop_channel();
	let command = shell("(sleep 60; echo late) & echo done");

	let ending = within(run_command(command, output.clone(), limits(Duration::from_secs(30)), &mut receiver))
		.await
		.expect("the command starts");

	assert!(matches!(ending, Ending::Exited(status) if status.success()), "{ending:?}");
	assert_eq!(output.text().text, "done\n");
}

/// Git takes away what it did not finish when it gets the chance.
#[tokio::test]
async fn a_command_that_is_stopped_can_tidy_up_first() {
	let output = Output::default();
	let (stop, mut receiver) = stop_channel();
	let command = shell("trap 'echo tidy; exit 1' TERM; echo ready; while :; do sleep 0.01; done");
	let limits = CommandLimits { duration: Duration::from_secs(30), grace: Duration::from_secs(10) };

	let stopping = async {
		while output.text().text.is_empty() {
			tokio::time::sleep(Duration::from_millis(5)).await;
		}

		stop.send(Stop::Unwanted).expect("the command runs");
	};

	let (ending, ()) =
		within(async { return tokio::join!(run_command(command, output.clone(), limits, &mut receiver), stopping) })
			.await;

	assert!(matches!(ending, Ok(Ending::Stopped(Stop::Unwanted))), "{ending:?}");
	// A shell can also say that its own command was ended.
	assert!(output.text().text.ends_with("tidy\n"), "{output:?}");
}

#[tokio::test]
async fn a_command_that_does_not_listen_is_killed() {
	let (_stop, mut receiver) = stop_channel();
	let command = shell("trap '' TERM; while :; do sleep 0.01; done");

	let ending =
		within(run_command(command, Output::default(), limits(Duration::from_millis(100)), &mut receiver)).await;

	assert!(matches!(ending, Ok(Ending::TimedOut)), "{ending:?}");
}
