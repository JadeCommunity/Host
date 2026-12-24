use super::Command;
use super::CommandLine;
use super::StateDirectoryArguments;
use super::StateDirectorySource;
use super::StatusError;
use super::StatusReport;
use super::StopError;
use clap::Parser;
use clap::error::ErrorKind;
use jade_protocol::FailedPlugin;
use jade_protocol::HostSessions;
use jade_protocol::HostStatusResult;
use jade_protocol::LoadedPlugin;
use jade_protocol::PluginIdentifier;
use std::ffi::OsString;
use std::path::PathBuf;

fn status() -> HostStatusResult {
	return HostStatusResult {
		version: "1.2.3".to_owned(),
		state_directory: "/state".to_owned(),
		socket: "/state/host.sock".to_owned(),
		loaded_plugins: vec![LoadedPlugin {
			identifier: PluginIdentifier::new("claude-code"),
			version: "0.4.0".to_owned(),
		}],
		failed_plugins: Vec::new(),
		configuration_problems: Vec::new(),
		environment_captured: true,
		environment_problem: None,
		sessions: Some(HostSessions::default()),
	};
}

#[test]
fn report_prints_the_version_the_directory_the_socket_and_the_plugins() {
	let report = StatusReport(&status()).to_string();

	assert!(report.contains("Version: 1.2.3"), "{report}");
	assert!(report.contains("State directory: /state"), "{report}");
	assert!(report.contains("Socket: /state/host.sock"), "{report}");
	assert!(report.contains("  claude-code 0.4.0"), "{report}");
	assert!(report.contains("Environment: captured from the login shell"), "{report}");
}

#[test]
fn report_names_a_plugin_that_did_not_load_with_its_reason() {
	let mut status = status();
	status
		.failed_plugins
		.push(FailedPlugin { plugin: "broken".to_owned(), reason: "the manifest has no name".to_owned() });

	let report = StatusReport(&status).to_string();

	assert!(report.contains("  broken: the manifest has no name"), "{report}");
}

#[test]
fn report_lists_the_problems_of_the_configuration() {
	let mut status = status();
	status
		.configuration_problems
		.push("the setting program takes its default".to_owned());

	let report = StatusReport(&status).to_string();

	assert!(report.contains("  the setting program takes its default"), "{report}");
}

#[test]
fn report_says_why_the_environment_was_not_captured() {
	let mut status = status();
	status.environment_captured = false;
	status.environment_problem = Some("the shell did not finish within 10 seconds".to_owned());

	let report = StatusReport(&status).to_string();

	assert!(
		report.contains("not captured from the login shell (the shell did not finish within 10 seconds)"),
		"{report}"
	);
}

#[test]
fn report_says_what_the_sessions_do() {
	let mut status = status();

	let cases = [
		(Some(HostSessions::default()), "Work: no session works\n"),
		(
			Some(HostSessions { working: 2, waiting_for_person: 1, starting: 0 }),
			"Work: 2 sessions work, 1 session waits for the person\n",
		),
		(None, "Work: unknown, because the host is older than this jade\n"),
	];

	for (sessions, line) in cases {
		status.sessions = sessions;

		let report = StatusReport(&status).to_string();

		assert!(report.contains(line), "{report}");
	}
}

#[test]
fn report_says_none_where_a_list_is_empty() {
	let mut status = status();
	status.loaded_plugins.clear();

	let report = StatusReport(&status).to_string();

	assert_eq!(report.matches("  none").count(), 3, "{report}");
}

#[test]
fn serve_takes_a_state_directory_and_a_configuration_file() -> Result<(), clap::Error> {
	let command_line =
		CommandLine::try_parse_from(["jade", "serve", "--state-directory", "/state", "--config", "/file.toml"])?;

	let Command::Serve(arguments) = command_line.command else {
		panic!("expected the serve command");
	};

	assert_eq!(arguments.state.state_directory, Some(PathBuf::from("/state")));
	assert_eq!(arguments.configuration, Some(PathBuf::from("/file.toml")));

	return Ok(());
}

#[test]
fn restart_takes_a_state_directory_and_a_configuration_file() -> Result<(), clap::Error> {
	let command_line =
		CommandLine::try_parse_from(["jade", "restart", "--state-directory", "/state", "--config", "/file.toml"])?;

	let Command::Restart(arguments) = command_line.command else {
		panic!("expected the restart command");
	};

	assert_eq!(arguments.serve.state.state_directory, Some(PathBuf::from("/state")));
	assert_eq!(arguments.serve.configuration, Some(PathBuf::from("/file.toml")));
	assert!(!arguments.ending.force, "a restart ends no work unless it is asked to");

	return Ok(());
}

#[test]
fn stop_takes_a_state_directory() -> Result<(), clap::Error> {
	let command_line = CommandLine::try_parse_from(["jade", "stop", "--state-directory", "/state"])?;

	let Command::Stop(arguments) = command_line.command else {
		panic!("expected the stop command");
	};

	assert_eq!(arguments.state.state_directory, Some(PathBuf::from("/state")));
	assert!(!arguments.ending.force, "a stop ends no work unless it is asked to");

	return Ok(());
}

#[test]
fn state_directory_comes_from_the_parameter_then_the_variable_then_the_default() {
	let named = StateDirectoryArguments { state_directory: Some(PathBuf::from("/parameter")) };
	let unnamed = StateDirectoryArguments::default();
	let variable = || return Some(OsString::from("/variable"));
	let default = || return Some(PathBuf::from("/default"));

	let cases = [
		(named.choose(variable(), default), "/parameter", StateDirectorySource::Parameter),
		(unnamed.choose(variable(), default), "/variable", StateDirectorySource::Variable),
		(unnamed.choose(Some(OsString::new()), default), "/default", StateDirectorySource::Default),
		(unnamed.choose(None, default), "/default", StateDirectorySource::Default),
	];

	for (chosen, path, source) in cases {
		let chosen = chosen.expect("a state directory");

		assert_eq!((chosen.path, chosen.source), (PathBuf::from(path), source));
	}

	assert_eq!(unnamed.choose(None, || return None), None);
}

#[test]
fn no_subcommand_prints_the_help() {
	let error = CommandLine::try_parse_from(["jade"]).expect_err("a subcommand is required");

	assert_eq!(error.kind(), ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand);
}

#[tokio::test]
async fn status_without_a_host_is_an_error_that_says_so() {
	let directory = tempfile::Builder::new()
		.prefix("jc")
		.tempdir_in("/tmp")
		.expect("a temporary folder");

	let state = directory.path().to_str().expect("a path in UTF-8");

	let command_line = CommandLine::try_parse_from(["jade", "status", "--state-directory", state]).expect("arguments");

	let error = command_line.execute().await.expect_err("no host runs");

	assert!(matches!(error, super::CommandLineError::Status(StatusError::NoHost { .. })), "{error}");
	assert!(error.to_string().contains("no host runs"), "{error}");
}

#[tokio::test]
async fn stop_without_a_host_is_an_error_that_says_so() {
	let directory = tempfile::Builder::new()
		.prefix("jc")
		.tempdir_in("/tmp")
		.expect("a temporary folder");

	let state = directory.path().to_str().expect("a path in UTF-8");

	let command_line = CommandLine::try_parse_from(["jade", "stop", "--state-directory", state]).expect("arguments");

	let error = command_line.execute().await.expect_err("no host runs");

	assert!(matches!(error, super::CommandLineError::Stop(StopError::NoHost { .. })), "{error}");
	assert!(error.to_string().contains("no host runs"), "{error}");
}
