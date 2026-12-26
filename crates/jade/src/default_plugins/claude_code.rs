//! The Claude Code plugin as the binary carries it, called through the plugin
//! host.
//!
//! Plugins plays the recordings of Claude Code through the plugin, in the
//! runner of a pinned revision of Host. These tests show that it works in this
//! one, under the limits of the host.

use super::AGENT_FILES;
use super::DEFAULT_PLUGINS;
use super::RUNNER;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::Availability;
use jade_host::plugin::DriverAction;
use jade_host::plugin::DriverCommand;
use jade_host::plugin::ListingAnswer;
use jade_host::plugin::Plugin;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use jade_host::plugin::SessionStart;
use jade_host::plugin::SignIn;
use jade_host::plugin::VersionSupport;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ContextPart;
use jade_protocol::ContextPartKind;
use jade_protocol::ImageMediaType;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::Plan;
use jade_protocol::PromptContent;
use jade_protocol::PromptImage;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::Update;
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

/// A host with the default plugins, whose PATH is `path`.
fn host(path: &Path) -> (PluginHost, HostEnvironment) {
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };
	let service = BTreeMap::from([("PATH".to_owned(), path.display().to_string())]);
	let environment = HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service.clone());
	let for_host = HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);

	let plugin_options = PluginOptions::new(PluginLimits::default(), for_host)
		.with_runner(RUNNER)
		.with_agent_files(path.join(AGENT_FILES));
	let host = PluginHost::load_with_defaults(DEFAULT_PLUGINS, None, plugin_options).expect("the plugin host loads");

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
	let status = within(claude_code(&host).detect(AGENT)).await.expect("detection runs");

	assert!(matches!(launch.availability(&environment), Availability::Found(path) if path.ends_with("claude")));
	assert_eq!(status.version.as_deref(), Some("2.1.332"));
	assert!(matches!(status.support, VersionSupport::Supported));
	assert!(matches!(status.sign_in, SignIn::SignedIn));
}

#[tokio::test]
async fn claude_code_that_is_signed_out_needs_a_sign_in_with_the_command_that_does_it() {
	let folder = folder_with_claude_exiting("2.1.332 (Claude Code)", 1);
	let (host, _) = host(folder.path());

	let status = within(claude_code(&host).detect(AGENT)).await.expect("detection runs");

	let SignIn::Required(hint) = status.sign_in else {
		panic!("claude auth status exits with 1 when Claude Code is signed out");
	};

	assert!(hint.contains("claude auth login"), "{hint}");
}

#[tokio::test]
async fn claude_code_whose_sign_in_command_fails_in_another_way_says_nothing_about_the_sign_in() {
	let folder = folder_with_claude_exiting("2.1.332 (Claude Code)", 2);
	let (host, _) = host(folder.path());

	let status = within(claude_code(&host).detect(AGENT)).await.expect("detection runs");

	assert!(matches!(status.sign_in, SignIn::Unknown));
}

#[tokio::test]
async fn claude_code_shows_as_missing_with_its_install_hint() {
	let empty = tempfile::tempdir().expect("a temporary folder");
	let (host, environment) = host(empty.path());

	let launch = claude_code(&host).launch(AGENT).expect("the plugin declares the agent");
	let (_, declaration) = host
		.agents()
		.find(|(plugin, _)| return plugin.manifest().identifier == PLUGIN)
		.expect("the agent is declared");

	assert!(matches!(launch.availability(&environment), Availability::Missing { .. }));

	let hint = declaration.install_hint.as_deref().expect("an install hint");

	assert!(hint.contains("https://claude.ai/install.sh"), "{hint}");
	assert_eq!(declaration.configuration_variable.as_deref(), Some("CLAUDE_CONFIG_DIR"));
	assert_eq!(declaration.program, "claude");

	let status = within(claude_code(&host).detect(AGENT)).await.expect("detection runs");

	assert_eq!(status.version, None);
}

#[tokio::test]
async fn claude_code_older_than_the_oldest_supported_version_needs_an_update() {
	let folder = folder_with_claude("2.1.331 (Claude Code)");
	let (host, _) = host(folder.path());

	let status = within(claude_code(&host).detect(AGENT)).await.expect("detection runs");

	assert_eq!(status.version.as_deref(), Some("2.1.331"));

	let VersionSupport::Unsupported(hint) = status.support else {
		panic!("the plugin does not support this version");
	};

	assert!(hint.contains("2.1.332"), "{hint}");
}

/// The answer of Claude Code to the request `request` of the driver.
fn answer(request: &str, response: &Value) -> String {
	return json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": request, "response": response },
	})
	.to_string();
}

/// The answer to `initialize`, with one model.
fn models() -> String {
	let model = json!({ "value": "default", "displayName": "Default", "supportedEffortLevels": ["low", "high"] });

	return answer("jade-1", &json!({ "models": [model], "current_permission_mode": "plan" }));
}

#[tokio::test]
async fn claude_code_lists_its_models_and_its_permission_modes() {
	let folder = folder_with_claude("2.1.339 (Claude Code)");
	let (host, _) = host(folder.path());
	let plugin = claude_code(&host);

	let listing = within(plugin.list_models(AGENT)).await.expect("the driver gives the listing");
	let launch = plugin
		.driver_launch(AGENT, &listing.arguments, &listing.environment)
		.expect("the plugin declares the agent");

	assert_eq!(launch.program, "claude");
	assert!(launch.arguments.contains(&"--no-session-persistence".to_owned()), "{:?}", launch.arguments);
	assert!(listing.input.ends_with(b"\n"), "the last message ends with a line feed");

	// The driver reads the effort before the models, so both lines go to the same instance.
	let settings = answer("jade-settings", &json!({ "applied": { "effort": "high" } }));
	let nothing = within(plugin.on_listing_output(AGENT, &settings))
		.await
		.expect("the line translates");
	let answer = within(plugin.on_listing_output(AGENT, &models()))
		.await
		.expect("the line translates");

	let Some(ListingAnswer::Offer(offer)) = answer else {
		panic!("the offer comes with the models: {answer:?}");
	};

	assert_eq!(nothing, None);
	assert_eq!(offer.models[0].value, "default");
	assert_eq!(offer.models[0].default_effort.as_deref(), Some("high"));
	assert!(offer.models[0].images.is_some(), "the model takes images");
	assert_eq!(offer.default_mode.as_deref(), Some("plan"));
}

/// A turn in which Claude Code asks for permission. The person answers, and
/// nothing before that writes an answer (D-0034).
#[tokio::test]
async fn claude_code_asks_the_person_before_it_runs_a_command() {
	let empty = tempfile::tempdir().expect("a temporary folder");
	let (host, _) = host(empty.path());
	let plugin = claude_code(&host);
	let session = SessionIdentifier::new("session-1");

	let start = SessionStart {
		session: session.clone(),
		agent: AgentIdentifier::new(AGENT),
		folder: "/work/project".to_owned(),
		agent_session: Some(AgentSessionIdentifier::new("claude-1")),
		plan: Plan::default(),
		model: None,
		mode: Some("plan".to_owned()),
	};

	let launch = within(plugin.start_session(&start)).await.expect("the session starts");

	assert_eq!(launch.arguments[launch.arguments.len() - 4..], ["--resume", "claude-1", "--permission-mode", "plan"]);
	assert!(
		launch
			.arguments
			.windows(2)
			.any(|pair| return pair == ["--thinking-display", "summarized"]),
		"{:?}",
		launch.arguments
	);

	assert_eq!(launch.environment.get("CLAUDE_CODE_ENABLE_TODO_TOOLS").map(String::as_str), Some("1"));

	let image = PromptImage { media_type: ImageMediaType::Png, data: "AAAA".to_owned() };
	let prompt = DriverCommand::Prompt(vec![
		PromptContent::Image(image),
		PromptContent::Text(TextContent::new("List the files.")),
	]);

	let prompted = within(plugin.on_command(&session, &prompt))
		.await
		.expect("the prompt translates");

	let [DriverAction::Write(bytes)] = prompted.as_slice() else {
		panic!("the prompt goes to Claude Code: {prompted:?}");
	};

	let written: Value = serde_json::from_slice(bytes).expect("the driver writes JSON");
	let source = json!({ "type": "base64", "media_type": "image/png", "data": "AAAA" });

	assert_eq!(
		written["message"]["content"],
		json!([{ "type": "image", "source": source }, { "type": "text", "text": "List the files." }])
	);

	let input = json!({ "command": "ls" });
	let call = json!({ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": input });
	let request = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": input, "tool_use_id": "toolu_1" });
	let mut asked = Vec::new();

	for line in [
		json!({ "type": "assistant", "message": { "id": "msg_1", "content": [call] } }),
		json!({ "type": "control_request", "request_id": "request-1", "request": request }),
	] {
		asked.extend(
			within(plugin.on_output(&session, &line.to_string()))
				.await
				.expect("the line translates"),
		);
	}

	let [DriverAction::Emit(_), DriverAction::Emit(_), DriverAction::AskPermission(permission)] = asked.as_slice()
	else {
		panic!("the tool call, its wait and the request: {asked:?}");
	};

	assert_eq!(permission.title, "Run ls");

	let allow = DriverCommand::AnswerPermission {
		request: permission.identifier.clone(),
		option: PermissionOptionIdentifier::new("allow"),
	};

	let allowed = within(plugin.on_command(&session, &allow))
		.await
		.expect("the answer translates");

	let Some(DriverAction::Write(bytes)) = allowed.first() else {
		panic!("the answer goes to Claude Code: {allowed:?}");
	};

	let written: Value = serde_json::from_slice(bytes).expect("the driver writes JSON");

	assert_eq!(written["response"]["request_id"], "request-1");
	assert_eq!(written["response"]["response"], json!({ "behavior": "allow", "updatedInput": input }));

	let result = json!({ "type": "result", "subtype": "success", "is_error": false, "stop_reason": "end_turn" });
	let ended = within(plugin.on_output(&session, &result.to_string()))
		.await
		.expect("the line translates");

	assert_eq!(ended.last(), Some(&DriverAction::EndTurn(Some(StopReason::TurnEnded))));
}

/// The driver asks what fills the context once a turn ended, so that no prompt
/// waits for the answer.
#[tokio::test]
async fn claude_code_says_what_fills_the_context_after_a_turn() {
	let empty = tempfile::tempdir().expect("a temporary folder");
	let (host, _) = host(empty.path());
	let plugin = claude_code(&host);
	let session = SessionIdentifier::new("session-1");

	let start = SessionStart {
		session: session.clone(),
		agent: AgentIdentifier::new(AGENT),
		folder: "/work/project".to_owned(),
		agent_session: None,
		plan: Plan::default(),
		model: None,
		mode: None,
	};

	within(plugin.start_session(&start)).await.expect("the session starts");

	let prompt = DriverCommand::Prompt(vec![PromptContent::Text(TextContent::new("Hello"))]);
	within(plugin.on_command(&session, &prompt))
		.await
		.expect("the prompt translates");

	let result = json!({ "type": "result", "subtype": "success", "total_cost_usd": 0.5 });
	let ended = within(plugin.on_output(&session, &result.to_string()))
		.await
		.expect("the line translates");

	let [DriverAction::Emit(_), DriverAction::Write(asked), DriverAction::EndTurn(_)] = ended.as_slice() else {
		panic!("the usage, the request for the context and the end of the turn: {ended:?}");
	};

	let asked: Value = serde_json::from_slice(asked).expect("the driver writes JSON");

	assert_eq!(asked["request"], json!({ "subtype": "get_context_usage", "detail": "summary" }));

	let answer = json!({
		"totalTokens": 900,
		"categories": [
			{ "id": "system_prompt", "name": "System prompt", "tokens": 300, "kind": "used" },
			{ "id": "custom_agents", "name": "Custom agents", "tokens": 600, "kind": "used" },
			{ "id": "free_space", "name": "Free space", "tokens": 199_100, "kind": "free" },
		],
	});

	let line = json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": asked["request_id"], "response": answer },
	});

	let answered = within(plugin.on_output(&session, &line.to_string()))
		.await
		.expect("the line translates");

	let [DriverAction::Emit(update)] = answered.as_slice() else {
		panic!("the answer gives the usage: {answered:?}");
	};

	let Update::SessionUsage(update) = update.as_ref() else {
		panic!("the answer gives the usage: {update:?}");
	};

	let part = |kind: ContextPartKind, name: Option<&str>, tokens: u64| {
		return ContextPart { kind, name: name.map(str::to_owned), tokens, estimated: true };
	};

	assert_eq!(update.usage.used_tokens, Some(900));
	assert_eq!(
		update.usage.parts,
		[part(ContextPartKind::SystemPrompt, None, 300), part(ContextPartKind::Other, Some("Custom agents"), 600),]
	);
}
