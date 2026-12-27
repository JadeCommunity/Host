use super::StatusSources;
use super::add_host_status;
use super::host_status;
use crate::configuration::Configuration;
use crate::configuration::EnvironmentChanges;
use crate::environment::CaptureOptions;
use crate::environment::HostEnvironment;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::socket::Router;
use crate::socket::Server;
use crate::socket::UnixSocketListener;
use crate::state::StateDirectory;
use jade_protocol::Capabilities;
use jade_protocol::Frame;
use jade_protocol::HostSessions;
use jade_protocol::HostStatusResult;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::Message;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::ResponsePayload;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::time::timeout;

type TestResult = Result<(), Box<dyn Error>>;

const PATIENCE: Duration = Duration::from_secs(10);

const AGENTS_MANIFEST: &str = r#"
identifier = "agents"
name = "Agents"
version = "1.2.3"
host_api_version = "0.7.0"

[[agents]]
identifier = "claude-code"
name = "Claude Code"
program = "claude"
"#;

fn environment(shell: &str) -> HostEnvironment {
	let service = BTreeMap::from([("PATH".to_owned(), "/usr/bin".to_owned())]);
	let options = CaptureOptions { shell: Some(PathBuf::from(shell)), ..CaptureOptions::default() };

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);
}

/// A folder with one plugin that loads and one whose manifest is not valid.
fn plugin_folder(directory: &Path) -> PathBuf {
	let plugins = directory.join("plugins");

	fs::create_dir_all(plugins.join("agents")).expect("the plugin folder");
	fs::write(plugins.join("agents/plugin.toml"), AGENTS_MANIFEST).expect("the manifest");

	fs::create_dir_all(plugins.join("broken")).expect("the plugin folder");
	fs::write(plugins.join("broken/plugin.toml"), "identifier = \"broken\"\n").expect("the manifest");

	return plugins;
}

/// The plugins of [`plugin_folder`], with what `configuration` says about them.
fn plugins_of(
	directory: &Path,
	configuration: &str,
	environment: &HostEnvironment,
) -> Result<PluginHost, Box<dyn Error>> {
	let mut plugins = PluginHost::load(&plugin_folder(directory), PluginLimits::default(), environment.clone())?;
	plugins.configure(&Configuration::parse(configuration)?, &BTreeMap::new());

	return Ok(plugins);
}

fn status_of(directory: &Path, configuration: &str, shell: &str) -> Result<HostStatusResult, Box<dyn Error>> {
	let state = StateDirectory::open(directory.join("state"))?;
	let environment = environment(shell);
	let plugins = plugins_of(directory, configuration, &environment)?;

	let socket = UnixSocketListener::path_in(&state);

	return Ok(host_status(&StatusSources {
		version: "9.8.7",
		state_directory: &state,
		socket: &socket,
		plugins: &plugins,
		environment: &environment,
	}));
}

#[test]
fn status_names_the_version_the_directory_and_the_socket() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "", "/nonexistent/shell")?;

	assert_eq!(status.version, "9.8.7");
	assert_eq!(status.state_directory, directory.path().join("state").display().to_string());
	assert_eq!(status.socket, directory.path().join("state/host.sock").display().to_string());

	return Ok(());
}

#[test]
fn status_lists_the_plugins_that_loaded() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "", "/nonexistent/shell")?;

	let loaded: Vec<(&str, &str)> = status
		.loaded_plugins
		.iter()
		.map(|plugin| return (plugin.identifier.as_str(), plugin.version.as_str()))
		.collect();

	assert_eq!(loaded, [("agents", "1.2.3")]);

	return Ok(());
}

#[test]
fn status_names_a_plugin_that_did_not_load_and_why() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "", "/nonexistent/shell")?;

	let [failed] = status.failed_plugins.as_slice() else {
		return Err(format!("expected one failed plugin, got {:?}", status.failed_plugins).into());
	};

	assert!(failed.plugin.ends_with("plugins/broken"), "{}", failed.plugin);
	assert!(failed.reason.contains("name"), "{}", failed.reason);

	return Ok(());
}

#[test]
fn status_reports_the_problems_of_the_configuration() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "[plugins.missing.settings]\nprogram = \"x\"\n", "/nonexistent/shell")?;

	let [problem] = status.configuration_problems.as_slice() else {
		return Err(format!("expected one problem, got {:?}", status.configuration_problems).into());
	};

	assert!(problem.contains("missing"), "{problem}");

	return Ok(());
}

#[test]
fn status_says_when_the_environment_was_not_captured() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "", "/nonexistent/shell")?;

	assert!(!status.environment_captured);
	assert!(
		status
			.environment_problem
			.is_some_and(|problem| return problem.contains("/nonexistent/shell"))
	);

	return Ok(());
}

#[test]
fn status_says_when_the_environment_was_captured() -> TestResult {
	let directory = tempfile::tempdir()?;

	let status = status_of(directory.path(), "", "/bin/sh")?;

	assert!(status.environment_captured);
	assert_eq!(status.environment_problem, None);

	return Ok(());
}

#[tokio::test]
async fn status_is_a_method_of_the_socket() -> TestResult {
	let directory = tempfile::Builder::new().prefix("js").tempdir_in("/tmp")?;
	let expected = status_of(directory.path(), "", "/nonexistent/shell")?;

	let state = StateDirectory::open(directory.path().join("state"))?;
	let listener = UnixSocketListener::bind_in(&state)?;
	let sessions = HostSessions { working: 2, waiting_for_person: 1, starting: 0 };
	// Off since the host started, so the answer cannot be the one of the start.
	let off = plugins_of(directory.path(), "[plugins.agents]\nenabled = false\n", &environment("/nonexistent/shell"))?;

	let router = add_host_status(Router::new(), expected.clone(), Arc::new(off), move || return sessions);
	let server = Server::new(router);
	let task = tokio::spawn(async move {
		let _ = server.serve(listener).await;
	});

	let stream = timeout(PATIENCE, UnixStream::connect(UnixSocketListener::path_in(&state))).await??;
	let (mut reader, mut writer) = stream.into_split();

	let initialize =
		InitializeParameters { versions: SUPPORTED_VERSIONS, capabilities: Capabilities::default(), client: None };
	let requests = [
		Request::new(RequestIdentifier::Number(1), INITIALIZE_METHOD, Some(serde_json::to_value(initialize)?)),
		Request::new(RequestIdentifier::Number(2), "host/status", Some(serde_json::json!({}))),
	];

	let mut result = None;

	for request in requests {
		write_frame(&mut writer, &Frame::from_json(&request)?).await?;

		let Some(Frame::Text(text)) = timeout(PATIENCE, read_frame(&mut reader)).await?? else {
			return Err("the host closed the connection".into());
		};

		let Message::Response(response) = Message::parse(&text)? else {
			return Err("the host sent something that is not a response".into());
		};

		result = Some(response.payload);
	}

	task.abort();

	let Some(ResponsePayload::Success { result }) = result else {
		return Err("the status request failed".into());
	};

	let mut expected = HostStatusResult { sessions: Some(sessions), ..expected };
	expected.loaded_plugins[0].off = true;

	assert_eq!(serde_json::from_value::<HostStatusResult>(result)?, expected);

	return Ok(());
}
