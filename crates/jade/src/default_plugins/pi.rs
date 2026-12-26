//! The Pi plugin as the host runs it: the one that the binary carries, a `pi`
//! program on a PATH that the test controls, and the calls of the host.
//!
//! Plugins plays the recordings of Pi through the plugin, in the runner of a
//! pinned revision of Host. These tests show that it works in this one, under
//! the limits of the host.

use super::AGENT_FILES;
use super::DEFAULT_PLUGINS;
use super::RUNNER;
use jade_host::configuration::Configuration;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::Availability;
use jade_host::plugin::DriverAction;
use jade_host::plugin::DriverCommand;
use jade_host::plugin::ListingAnswer;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use jade_host::plugin::SessionStart;
use jade_host::plugin::SignIn;
use jade_host::plugin::VersionSupport;
use jade_protocol::AgentIdentifier;
use jade_protocol::ContextPart;
use jade_protocol::ContextPartKind;
use jade_protocol::ImageMediaType;
use jade_protocol::Plan;
use jade_protocol::PromptContent;
use jade_protocol::PromptImage;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::ToolCallCategory;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

/// How long a call into the plugin may take before the test fails.
const LIMIT: Duration = Duration::from_secs(60);

/// How many times a detection tries again when the script that stands for Pi
/// is still busy, which happens on Linux when another thread forks while the
/// script is written.
const ATTEMPTS: u32 = 20;

fn environment(path: &Path) -> HostEnvironment {
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };
	let service = BTreeMap::from([("PATH".to_owned(), path.display().to_string())]);

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);
}

fn host(path: &Path) -> PluginHost {
	let host = PluginHost::load_with_defaults(
		DEFAULT_PLUGINS,
		None,
		PluginOptions::new(PluginLimits::default(), environment(path))
			.with_runner(RUNNER)
			.with_agent_files(path.join(AGENT_FILES)),
	)
	.expect("the plugin host loads");

	assert!(host.failures().is_empty(), "{:?}", host.failures());

	return host;
}

/// A folder with a `pi` that prints `version`, or with no `pi` at all.
fn folder_with_pi(version: Option<&str>) -> TempDir {
	let folder = tempfile::tempdir().expect("a temporary folder");

	if let Some(version) = version {
		let path = folder.path().join("pi");

		fs::write(&path, format!("#!/bin/sh\necho {version}\n")).expect("the script");
		fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the permissions");
	}

	return folder;
}

async fn detect(host: &PluginHost) -> jade_host::plugin::AgentStatus {
	let plugin = host.plugin("pi").expect("the plugin loaded");

	for _ in 0..ATTEMPTS {
		let status = tokio::time::timeout(LIMIT, plugin.detect("pi"))
			.await
			.expect("the detection ends in time")
			.expect("the detection works");

		if status.version.is_some() {
			return status;
		}

		tokio::time::sleep(Duration::from_millis(50)).await;
	}

	return tokio::time::timeout(LIMIT, plugin.detect("pi"))
		.await
		.expect("the detection ends in time")
		.expect("the detection works");
}

#[tokio::test]
async fn pi_on_the_path_is_installed_and_shows_its_version() {
	let folder = folder_with_pi(Some("1.8.0"));
	let host = host(folder.path());

	let launch = host
		.plugin("pi")
		.and_then(|plugin| return plugin.launch("pi"))
		.expect("the agent");

	let status = detect(&host).await;

	assert!(matches!(launch.availability(&environment(folder.path())), Availability::Found(_)));
	assert_eq!(status.version.as_deref(), Some("1.8.0"));
	assert!(matches!(status.support, VersionSupport::Supported));
	assert!(matches!(status.sign_in, SignIn::Unknown), "Pi has no command that says whether it is signed in");
}

#[test]
fn pi_missing_from_the_path_shows_as_missing_with_its_install_hint() {
	let folder = folder_with_pi(None);
	let host = host(folder.path());

	let launch = host
		.plugin("pi")
		.and_then(|plugin| return plugin.launch("pi"))
		.expect("the agent");

	let (_, declaration) = host
		.agents()
		.find(|(_, agent)| return agent.identifier == "pi")
		.expect("the agent");

	assert!(matches!(launch.availability(&environment(folder.path())), Availability::Missing { .. }));
	assert!(
		declaration
			.install_hint
			.as_deref()
			.is_some_and(|hint| return hint.contains("pi.dev"))
	);
}

#[tokio::test]
async fn pi_older_than_the_oldest_supported_version_needs_an_update() {
	let folder = folder_with_pi(Some("1.7.0"));
	let host = host(folder.path());

	let status = detect(&host).await;

	let VersionSupport::Unsupported(hint) = status.support else {
		panic!("1.7.0 is not supported");
	};

	assert_eq!(status.version.as_deref(), Some("1.7.0"));
	assert!(hint.contains("1.8.0"), "{hint}");
}

#[tokio::test]
async fn pi_detection_runs_pi_with_the_variables_set_for_pi() {
	let folder = tempfile::tempdir().expect("a temporary folder");
	let path = folder.path().join("pi");

	fs::write(&path, "#!/bin/sh\necho \"$JADE_PI_VERSION\"\n").expect("the script");
	fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the permissions");

	let mut host = host(folder.path());
	let configuration = Configuration::parse("[plugins.pi.settings]\nenvironment = { JADE_PI_VERSION = \"1.8.0\" }\n")
		.expect("a valid file");

	host.configure(&configuration, &BTreeMap::new());

	let status = detect(&host).await;

	assert_eq!(status.version.as_deref(), Some("1.8.0"), "the run of pi did not see JADE_PI_VERSION");
}

/// The commands that a driver writes to Pi, one on each line.
fn lines(bytes: &[u8]) -> VecDeque<Value> {
	return serde_json::Deserializer::from_slice(bytes)
		.into_iter()
		.collect::<Result<_, _>>()
		.expect("the driver writes JSON");
}

#[tokio::test]
async fn pi_lists_its_models_with_the_thinking_level_that_each_starts_on() {
	let folder = folder_with_pi(Some("1.8.0"));
	let host = host(folder.path());
	let plugin = host.plugin("pi").expect("the plugin");

	let listing = tokio::time::timeout(LIMIT, plugin.list_models("pi"))
		.await
		.expect("the call ends in time")
		.expect("the driver gives the listing");

	let launch = plugin
		.driver_launch("pi", &listing.arguments, &listing.environment)
		.expect("the plugin declares the agent");

	assert_eq!(launch.program, "pi");

	// The tools of Jade are an extension of Pi, which the host writes from the plugin (D-0160).
	let extension = folder.path().join(AGENT_FILES).join("pi/extension/jade.ts");
	assert!(extension.is_file());

	assert_eq!(launch.arguments, ["--extension", &extension.display().to_string(), "--mode", "rpc", "--no-session"]);

	assert!(listing.input.ends_with(b"\n"), "the last command ends with a line feed");

	let model = json!({ "id": "large", "provider": "example", "reasoning": true, "input": ["text", "image"] });
	let mut commands = lines(&listing.input);
	let mut level = "low";

	// Pi has one model, and settings with the level `low`.
	let offer = loop {
		let command = commands.pop_front().expect("the driver asks until it has the offer");
		let kind = command["type"].as_str().expect("a command has a type");

		let data = match kind {
			"get_available_models" => json!({ "models": [model] }),
			"get_state" => json!({ "model": model, "thinkingLevel": level }),
			"get_available_thinking_levels" => json!({ "levels": ["low", "high"] }),
			"cycle_thinking_level" => {
				level = "high";

				json!({ "level": level })
			}
			_ => {
				level = "low";

				model.clone()
			}
		};

		let line = json!({ "type": "response", "command": kind, "success": true, "data": data });
		let answer = tokio::time::timeout(LIMIT, plugin.on_listing_output("pi", &line.to_string()))
			.await
			.expect("the call ends in time")
			.expect("the line translates");

		match answer {
			Some(ListingAnswer::Write(bytes)) => commands.extend(lines(&bytes)),
			Some(ListingAnswer::Offer(offer)) => break offer,
			None => {}
		}
	};

	let efforts: Vec<&str> = offer.models[0]
		.efforts
		.iter()
		.map(|effort| return effort.value.as_str())
		.collect();

	assert_eq!(offer.models[0].value, "example/large");
	assert_eq!(efforts, ["low", "high"]);
	assert_eq!(offer.models[0].default_effort.as_deref(), Some("low"));
	assert!(offer.models[0].images.is_some(), "the model takes images");
	assert_eq!((offer.modes.len(), offer.default_mode.as_ref()), (0, None), "Pi has no modes");
}

/// What the driver emits for `lines` of Pi in a new session.
async fn emitted(lines: &[Value]) -> Vec<Update> {
	let folder = folder_with_pi(Some("1.8.0"));
	let host = host(folder.path());
	let plugin = host.plugin("pi").expect("the plugin");
	let session = SessionIdentifier::new("session-1");

	let start = SessionStart {
		session: session.clone(),
		agent: AgentIdentifier::new("pi"),
		folder: "/projects/jade".to_owned(),
		agent_session: None,
		plan: Plan::default(),
		model: None,
		mode: None,
	};

	tokio::time::timeout(LIMIT, plugin.start_session(&start))
		.await
		.expect("the call ends in time")
		.expect("the driver starts");

	let mut updates = Vec::new();

	for line in lines {
		let actions = tokio::time::timeout(LIMIT, plugin.on_output(&session, &line.to_string()))
			.await
			.expect("the call ends in time")
			.expect("the driver translates the line");

		updates.extend(actions.into_iter().filter_map(|action| {
			return match action {
				DriverAction::Emit(update) => Some(*update),
				_ => None,
			};
		}));
	}

	return updates;
}

#[tokio::test]
async fn driver_says_which_script_runs_a_tool() {
	let updates = emitted(&[
		json!({ "type": "tool_execution_start", "toolCallId": "call", "toolName": "codemode", "args": { "code": "" } }),
		json!({
			"type": "tool_execution_start",
			"toolCallId": "call/1",
			"toolName": "read",
			"args": { "path": "a" },
			"parentToolCallId": "call",
		}),
	])
	.await;

	let [Update::SessionToolCall(script), _, Update::SessionToolCall(read), _] = updates.as_slice() else {
		panic!("each call shows, and then runs: {updates:?}");
	};

	assert_eq!((script.category.as_ref(), script.parent.as_ref()), (Some(&ToolCallCategory::RunTools), None));
	assert_eq!(read.parent.as_ref(), Some(&script.tool_call));
}

#[tokio::test]
async fn driver_says_what_fills_the_context() {
	let updates = emitted(&[
		json!({ "type": "message_end", "message": { "role": "user", "content": "Hello" } }),
		json!({
			"type": "message_end",
			"message": {
				"role": "assistant",
				"content": [{ "type": "toolCall", "name": "ls", "arguments": {} }],
				"usage": { "totalTokens": 40, "output": 15 },
			},
		}),
	])
	.await;

	let [Update::SessionUsage(update)] = updates.as_slice() else {
		panic!("the answer gives the usage: {updates:?}");
	};

	let part = |kind: ContextPartKind, tokens: u64| return ContextPart { kind, name: None, tokens, estimated: true };

	assert_eq!(update.usage.used_tokens, Some(40));
	assert_eq!(update.usage.parts, [part(ContextPartKind::Messages, 25), part(ContextPartKind::ToolUses, 15)]);
}

#[tokio::test]
async fn driver_starts_pi_and_translates_what_it_prints() {
	let folder = folder_with_pi(Some("1.8.0"));
	let host = host(folder.path());
	let plugin = host.plugin("pi").expect("the plugin");

	let session = SessionIdentifier::new("session-1");

	let start = SessionStart {
		session: session.clone(),
		agent: AgentIdentifier::new("pi"),
		folder: "/projects/jade".to_owned(),
		agent_session: None,
		plan: Plan::default(),
		model: None,
		mode: None,
	};

	let launch = tokio::time::timeout(LIMIT, plugin.start_session(&start))
		.await
		.expect("the call ends in time")
		.expect("the driver starts");

	assert_eq!(launch.arguments, ["--mode", "rpc"]);
	assert_eq!(launch.actions.len(), 4);

	let image = PromptImage { media_type: ImageMediaType::Png, data: "AAAA".to_owned() };
	let prompt = vec![PromptContent::Text(TextContent::new("Say hello.")), PromptContent::Image(image)];
	let command = DriverCommand::Prompt(prompt);

	let actions = tokio::time::timeout(LIMIT, plugin.on_command(&session, &command))
		.await
		.expect("the call ends in time")
		.expect("the driver takes the prompt");

	let [DriverAction::Write(bytes)] = actions.as_slice() else {
		panic!("the prompt goes to Pi: {actions:?}");
	};

	let written: Value = serde_json::from_slice(bytes).expect("the driver writes JSON");

	assert_eq!(written["message"], "Say hello.");
	assert_eq!(written["images"], json!([{ "type": "image", "data": "AAAA", "mimeType": "image/png" }]));

	let line =
		r#"{"type":"message_start","message":{"role":"assistant","content":[],"stopReason":"pending","timestamp":5}}"#;
	tokio::time::timeout(LIMIT, plugin.on_output(&session, line))
		.await
		.expect("in time")
		.expect("a line");

	let line =
		r#"{"type":"message_update","assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"Hello"}}"#;

	let actions = tokio::time::timeout(LIMIT, plugin.on_output(&session, line))
		.await
		.expect("the call ends in time")
		.expect("the driver translates the line");

	assert!(
		matches!(actions.as_slice(), [DriverAction::Emit(update)] if matches!(update.as_ref(), Update::SessionMessageChunk(_)))
	);

	let line = r#"{"type":"agent_settled","aborted":false}"#;

	let actions = tokio::time::timeout(LIMIT, plugin.on_output(&session, line))
		.await
		.expect("the call ends in time")
		.expect("the driver translates the line");

	assert_eq!(actions, [DriverAction::EndTurn(Some(StopReason::TurnEnded))]);
}
