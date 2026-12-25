use super::support::environment;
use super::support::within;
use crate::plugin::ProgramAccess;
use crate::plugin::bindings::jade::host::programs::Failure;
use crate::plugin::bindings::jade::host::programs::Host;
use crate::plugin::bindings::jade::host::programs::Limits;
use crate::plugin::bindings::jade::host::programs::Output;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

fn access() -> ProgramAccess {
	return ProgramAccess::new(
		["echo", "sh", "sleep", "yes", "false", "jade-no-such-program"],
		Arc::new(environment()),
	);
}

async fn run(name: &str, arguments: Vec<String>, limits: Limits) -> Result<Output, Failure> {
	return within(access().run(name.to_owned(), arguments, limits)).await;
}

async fn find(name: &str) -> Option<String> {
	return within(access().find(name.to_owned())).await;
}

fn limits(timeout_milliseconds: u32, output_bytes: u32) -> Limits {
	return Limits { timeout_milliseconds, output_bytes };
}

fn arguments(values: &[&str]) -> Vec<String> {
	return values.iter().map(|value| return (*value).to_owned()).collect();
}

#[tokio::test]
async fn find_returns_the_absolute_path_of_a_named_program() {
	let path = find("echo").await.expect("echo is on the PATH");

	assert!(path.starts_with('/') && path.ends_with("/echo"), "{path}");
}

#[tokio::test]
async fn find_returns_nothing_for_a_program_the_manifest_does_not_name() {
	assert_eq!(find("ls").await, None);
}

#[tokio::test]
async fn find_returns_nothing_for_a_path() {
	assert_eq!(find("/bin/echo").await, None);
}

#[tokio::test]
async fn run_returns_what_the_program_printed() {
	let output = run("echo", arguments(&["hello"]), limits(5000, 1024)).await.expect("echo runs");

	assert_eq!((output.exit_code, output.standard_output.as_str()), (0, "hello\n"));
}

#[tokio::test]
async fn run_reports_a_non_zero_exit_code_as_output() {
	let output = run("false", Vec::new(), limits(5000, 1024)).await.expect("false runs");

	assert_eq!(output.exit_code, 1);
}

#[tokio::test]
async fn run_refuses_a_program_the_manifest_does_not_name() {
	let result = run("ls", Vec::new(), limits(5000, 1024)).await;

	assert!(matches!(result, Err(Failure::NotDeclared)));
}

#[tokio::test]
async fn run_reports_a_named_program_that_is_not_on_the_path() {
	let result = run("jade-no-such-program", Vec::new(), limits(5000, 1024)).await;

	assert!(matches!(result, Err(Failure::NotFound)));
}

#[tokio::test]
async fn run_stops_a_program_at_its_timeout() {
	let start = Instant::now();
	let result = run("sleep", arguments(&["30"]), limits(100, 1024)).await;

	assert!(matches!(result, Err(Failure::TimedOut)));
	assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn run_stops_a_program_at_its_output_limit() {
	let start = Instant::now();
	let result = run("yes", Vec::new(), limits(10_000, 64)).await;

	assert!(matches!(result, Err(Failure::OutputTooLarge)));
	assert!(start.elapsed() < Duration::from_secs(10));
}
