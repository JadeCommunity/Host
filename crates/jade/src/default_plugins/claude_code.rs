//! The Claude Code plugin as the binary carries it: the component that
//! `host:plugins` built, called through the plugin host.

use super::DEFAULT_PLUGINS;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::Availability;
use jade_host::plugin::DriverAction;
use jade_host::plugin::DriverCommand;
use jade_host::plugin::Plugin;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use jade_host::plugin::SessionStart;
use jade_host::plugin::SignIn;
use jade_host::plugin::VersionSupport;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::Plan;
use jade_protocol::QuestionIdentifier;
use jade_protocol::SessionIdentifier;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

const PLUGIN: &str = "claude-code";
const AGENT: &str = "claude-code";

/// How long a test may take before it fails, so that one that hangs does not stop the run.
const TEST_LIMIT: Duration = Duration::from_secs(120);

/// The folder of the recordings, which the tests of the plugin replay without the component.
fn recordings() -> PathBuf {
	return Path::new(env!("CARGO_MANIFEST_DIR")).join("../jade-plugin-claude-code/recordings");
}

/// A host with the default plugins, whose PATH is `path`.
fn host(path: &Path) -> (PluginHost, HostEnvironment) {
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };
	let service = BTreeMap::from([("PATH".to_owned(), path.display().to_string())]);
	let environment = HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service.clone());
	let for_host = HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);

	let host =
		PluginHost::load_with_defaults(DEFAULT_PLUGINS, None, PluginOptions::new(PluginLimits::default(), for_host))
			.expect("the plugin host loads");

	assert!(host.failures().is_empty(), "{:?}", host.failures());

	return (host, environment);
}

/// A folder on the PATH with a `claude` that prints `version` for `--version`,
/// and is signed in: `claude auth status` exits with 0.
fn folder_with_claude(version: &str) -> TempDir {
	return folder_with_claude_exiting(version, 0);
}

/// A folder on the PATH with a `claude` that prints `version` for `--version`,
/// and exits with `sign_in_code` for `claude auth status`.
fn folder_with_claude_exiting(version: &str, sign_in_code: i32) -> TempDir {
	let folder = tempfile::tempdir().expect("a temporary folder");
	let program = folder.path().join("claude");

	let script = format!("#!/bin/sh\nif [ \"$1\" = auth ]; then exit {sign_in_code}; fi\necho '{version}'\n");

	fs::write(&program, script).expect("the program");
	fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the program is executable");

	return folder;
}

fn claude_code(host: &PluginHost) -> &Plugin {
	return host.plugin(PLUGIN).expect("the Claude Code plugin is a default plugin");
}

async fn within<T>(future: impl Future<Output = T>) -> T {
	return tokio::time::timeout(TEST_LIMIT, future)
		.await
		.unwrap_or_else(|_| panic!("the test took longer than {TEST_LIMIT:?}"));
}

#[tokio::test]
async fn claude_code_shows_as_installed_with_its_version() {
	let folder = folder_with_claude("2.1.332 (Claude Code)");
	let (host, environment) = host(folder.path());

	let launch = claude_code(&host).launch(AGENT).expect("the plugin declares the agent");
	let status = within(host.detect(PLUGIN, AGENT)).await.expect("detection runs");

	assert!(matches!(launch.availability(&environment), Availability::Found(path) if path.ends_with("claude")));
	assert_eq!(status.version.as_deref(), Some("2.1.332"));
	assert_eq!(status.support, VersionSupport::Supported);
	assert_eq!(status.sign_in, SignIn::SignedIn);
}

#[tokio::test]
async fn claude_code_that_is_signed_out_needs_a_sign_in_with_the_command_that_does_it() {
	let folder = folder_with_claude_exiting("2.1.332 (Claude Code)", 1);
	let (host, _) = host(folder.path());

	let status = within(host.detect(PLUGIN, AGENT)).await.expect("detection runs");

	let SignIn::Required { hint } = status.sign_in else {
		panic!("claude auth status exits with 1 when Claude Code is signed out");
	};

	assert!(hint.contains("claude auth login"), "{hint}");
}

#[tokio::test]
async fn claude_code_whose_sign_in_command_fails_in_another_way_says_nothing_about_the_sign_in() {
	let folder = folder_with_claude_exiting("2.1.332 (Claude Code)", 2);
	let (host, _) = host(folder.path());

	let status = within(host.detect(PLUGIN, AGENT)).await.expect("detection runs");

	assert_eq!(status.sign_in, SignIn::Unknown);
}

#[tokio::test]
async fn claude_code_shows_as_missing_with_its_install_hint() {
	let empty = tempfile::tempdir().expect("a temporary folder");
	let (host, environment) = host(empty.path());

	let launch = claude_code(&host).launch(AGENT).expect("the plugin declares the agent");
	let (_, declaration) = host
		.agents()
		.find(|(plugin, _)| return *plugin == PLUGIN)
		.expect("the agent is declared");

	assert!(matches!(launch.availability(&environment), Availability::Missing { .. }));

	let hint = declaration.install_hint.as_deref().expect("an install hint");

	assert!(hint.contains("https://claude.ai/install.sh"), "{hint}");
	assert_eq!(declaration.configuration_variable.as_deref(), Some("CLAUDE_CONFIG_DIR"));
	assert_eq!(declaration.program, "claude");

	let status = within(host.detect(PLUGIN, AGENT)).await.expect("detection runs");

	assert_eq!(status.version, None);
}

#[tokio::test]
async fn claude_code_older_than_the_oldest_supported_version_needs_an_update() {
	let folder = folder_with_claude("2.1.331 (Claude Code)");
	let (host, _) = host(folder.path());

	let status = within(host.detect(PLUGIN, AGENT)).await.expect("detection runs");

	assert_eq!(status.version.as_deref(), Some("2.1.331"));

	let VersionSupport::Unsupported { hint } = status.support else {
		panic!("the plugin does not support this version");
	};

	assert!(hint.contains("2.1.332"), "{hint}");
}

#[tokio::test]
async fn claude_code_lists_what_it_offers_through_the_component_as_the_recording_expects() {
	let folder = folder_with_claude("2.1.339 (Claude Code)");
	let (host, _) = host(folder.path());
	let plugin = claude_code(&host);

	let text = fs::read_to_string(recordings().join("models.jsonl")).expect("the recording");
	let events: Vec<Value> = text
		.lines()
		.map(|line| return serde_json::from_str(line).expect("an event is JSON"))
		.collect();

	let listing = within(plugin.list_models(AGENT)).await.expect("the driver gives the listing");
	let launch = plugin.listing_launch(AGENT, &listing).expect("the plugin declares the agent");
	let input: Vec<Value> = listing
		.input
		.split(|byte| return *byte == b'\n')
		.filter(|frame| return !frame.is_empty())
		.map(|frame| return serde_json::from_slice(frame).expect("each frame is JSON"))
		.collect();

	assert_eq!(launch.program, "claude");
	assert_eq!(json!(launch.arguments), events[0]["arguments"]);
	assert_eq!(json!(input), events[0]["input"]);
	assert!(listing.input.ends_with(b"\n"), "the last frame ends with a line feed");

	// The lines go to the component in order, as in a run, since it reads the effort before the models.
	for (index, event) in events.iter().enumerate().skip(1) {
		let offer = within(plugin.on_listing_output(AGENT, &event["line"].to_string()))
			.await
			.expect("the line translates");

		assert_eq!(json!(offer), event["offer"], "event {index}");
	}
}

/// The start of a session as the `start` member of an event of a recording says.
fn session_start(start: &Value) -> SessionStart {
	return SessionStart {
		session: SessionIdentifier::new("session-1"),
		agent: AgentIdentifier::new(AGENT),
		folder: "/work/project".to_owned(),
		agent_session: start
			.get("agentSession")
			.and_then(Value::as_str)
			.map(AgentSessionIdentifier::new),
		plan: start
			.get("plan")
			.map_or_default(|plan| return serde_json::from_value::<Plan>(plan.clone()).expect("a plan")),
		model: start
			.get("model")
			.map(|model| return serde_json::from_value(model.clone()).expect("a model")),
		mode: start.get("mode").and_then(Value::as_str).map(str::to_owned),
	};
}

fn driver_command(command: &Value) -> DriverCommand {
	if command == "cancel" {
		return DriverCommand::Cancel;
	}

	if let Some(prompt) = command.get("prompt") {
		return DriverCommand::Prompt(serde_json::from_value(prompt.clone()).expect("a prompt"));
	}

	if let Some(answer) = command.get("answerPermission") {
		return DriverCommand::AnswerPermission {
			request: PermissionRequestIdentifier::new(answer["request"].as_str().expect("a request")),
			option: PermissionOptionIdentifier::new(answer["option"].as_str().expect("an option")),
		};
	}

	if let Some(answer) = command.get("answerQuestion") {
		return DriverCommand::AnswerQuestion {
			question: QuestionIdentifier::new(answer["question"].as_str().expect("a question")),
			answer: serde_json::from_value(answer["answer"].clone()).expect("an answer"),
		};
	}

	if let Some(change) = command.get("changeConfiguration") {
		return DriverCommand::ChangeConfiguration {
			option: ConfigurationOptionIdentifier::new(change["option"].as_str().expect("an option")),
			value: serde_json::from_value(change["value"].clone()).expect("a value"),
		};
	}

	panic!("a command of a recording: {command}");
}

/// An action of the host's decoded form as the recordings store it.
fn stored(action: &DriverAction) -> Value {
	return match action {
		DriverAction::Emit(update) => json!({ "emit": update }),
		DriverAction::Write(bytes) => {
			let line = std::str::from_utf8(bytes).expect("the driver writes text");

			assert!(line.ends_with('\n'), "a frame ends with a line feed");

			json!({ "write": serde_json::from_str::<Value>(line).expect("the driver writes JSON") })
		}
		DriverAction::AskPermission(request) => json!({ "askPermission": request }),
		DriverAction::AskQuestion(question) => json!({ "askQuestion": question }),
		DriverAction::EndTurn(reason) => json!({ "endTurn": reason }),
		DriverAction::SignInRequired(hint) => json!({ "signInRequired": hint }),
		DriverAction::Stop => json!("stop"),
	};
}

/// What the component does for one event of a recording.
async fn translate(plugin: &Plugin, event: &Value) -> Vec<DriverAction> {
	let session = SessionIdentifier::new("session-1");

	if let Some(start) = event.get("start") {
		let launch = within(plugin.start_session(&session_start(start)))
			.await
			.expect("the session starts");

		let arguments: Vec<String> = serde_json::from_value(event["arguments"].clone()).expect("arguments");
		let environment: BTreeMap<String, String> =
			serde_json::from_value(event["environment"].clone()).expect("an environment");

		assert_eq!(launch.arguments, arguments);
		assert_eq!(launch.environment, environment);

		return launch.actions;
	}

	if let Some(frame) = event.get("line") {
		return within(plugin.on_output(&session, &frame.to_string()))
			.await
			.expect("the line translates");
	}

	if let Some(command) = event.get("command") {
		return within(plugin.on_command(&session, &driver_command(command)))
			.await
			.expect("the command translates");
	}

	panic!("an event of a recording: {event}");
}

#[tokio::test]
async fn the_component_translates_every_recording_as_the_plugin_does() {
	let empty = tempfile::tempdir().expect("a temporary folder");

	// `models.jsonl` is a listing of the models, not a session, and has a test of its own.
	let mut names: Vec<PathBuf> = fs::read_dir(recordings())
		.expect("the folder of recordings")
		.map(|entry| return entry.expect("an entry").path())
		.filter(|path| return path.extension().is_some_and(|extension| return extension == "jsonl"))
		.filter(|path| return path.file_stem().is_none_or(|stem| return stem != "models"))
		.collect();

	names.sort();

	assert!(names.len() >= 9, "{names:?}");

	// One instance plays every recording, as a host runs many sessions in one. Starting a session resets it.
	let (host, _) = host(empty.path());
	let plugin = claude_code(&host);

	for path in names {
		let text = fs::read_to_string(&path).expect("the recording");

		for (index, line) in text.lines().enumerate() {
			let event: Value = serde_json::from_str(line).expect("an event is JSON");
			let actions: Vec<Value> = translate(plugin, &event).await.iter().map(stored).collect();

			assert_eq!(Value::Array(actions), event["actions"], "{}, event {index}", path.display());
		}
	}
}
