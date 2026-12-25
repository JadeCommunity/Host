use super::support::Plugins;
use super::support::behavior_component;
use super::support::driver_component;
use super::support::loaded;
use super::support::within;
use crate::configuration::Configuration;
use crate::plugin::CallError;
use crate::plugin::DriverAction;
use crate::plugin::DriverCommand;
use crate::plugin::ListingAnswer;
use crate::plugin::LoadError;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::plugin::SessionStart;
use crate::plugin::VersionSupport;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::ContentBlock;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::Plan;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::SelectValue;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextAnswer;
use jade_protocol::TextContent;
use jade_protocol::ToolCallCommand;
use jade_protocol::ToolCallUpdate;
use jade_protocol::Update;
use serde_json::json;
use std::collections::BTreeMap;

const DRIVER: &str = r#"
identifier = "driver"
name = "Driver"
version = "0.1.0"
host_api_version = "0.7.0"
interfaces = ["programs"]
programs = ["sh"]
exports = ["driver"]
component = "plugin.wasm"

[[agents]]
identifier = "test"
name = "Test"
program = "test-agent"

[[settings]]
key = "model"
title = "Model"
type = "text"
default = "small"

[[settings]]
key = "effort"
title = "Effort"
type = "integer"
default = 1
"#;

fn session() -> SessionIdentifier {
	return SessionIdentifier::new("session-1");
}

fn load_driver() -> PluginHost {
	let plugins = Plugins::new();
	plugins.add_with("driver", DRIVER, driver_component());

	let host = plugins.load();

	assert!(host.failures().is_empty(), "{:?}", host.failures());

	return host;
}

fn driver(host: &PluginHost) -> &Plugin {
	return host.plugin("driver").expect("the driver plugin loaded");
}

fn start(agent: &str, agent_session: Option<&str>) -> SessionStart {
	return SessionStart {
		session: session(),
		agent: AgentIdentifier::new(agent),
		folder: "/projects/jade".to_owned(),
		agent_session: agent_session.map(AgentSessionIdentifier::new),
		plan: Plan::default(),
		model: None,
		mode: None,
	};
}

fn chunk(text: &str) -> DriverAction {
	return DriverAction::Emit(Box::new(Update::SessionMessageChunk(MessageChunk {
		session: session(),
		message: MessageIdentifier::new("reply"),
		role: MessageRole::Assistant,
		content: ContentBlock::Text(TextContent::new(text)),
	})));
}

fn write(text: &str) -> DriverAction {
	return DriverAction::Write(format!("{text}\n").into_bytes());
}

async fn output(host: &PluginHost, line: &str) -> Result<Vec<DriverAction>, CallError> {
	return within(driver(host).on_output(&session(), line)).await;
}

/// The error of a line whose single `raw` instruction emits `update`.
async fn refused_update(update: &serde_json::Value) -> String {
	let host = load_driver();

	let error = output(&host, &format!("raw {update}"))
		.await
		.expect_err("the host refuses the update");

	assert!(matches!(error, CallError::InvalidAction { action: "emit", position: 1, .. }), "{error}");

	return error.to_string();
}

#[tokio::test]
async fn driver_round_trip_returns_the_actions_in_order() {
	let host = load_driver();

	let actions = output(&host, "text hello; echo ack; ask; question; end; stop")
		.await
		.expect("the call works");

	assert_eq!(actions.len(), 6, "{actions:?}");
	assert_eq!(actions[0], chunk("hello"));
	assert_eq!(actions[1], write("ack"));

	let DriverAction::AskPermission(request) = &actions[2] else {
		panic!("the third action asks for permission: {actions:?}");
	};

	assert_eq!(request.identifier, PermissionRequestIdentifier::new("request"));
	assert_eq!(request.status, PermissionRequestStatus::Pending);
	assert_eq!(request.options.len(), 2);

	let DriverAction::AskQuestion(question) = &actions[3] else {
		panic!("the fourth action asks a question: {actions:?}");
	};

	assert_eq!(question.identifier, QuestionIdentifier::new("question"));
	assert_eq!(question.status, QuestionStatus::Pending);

	assert_eq!(actions[4], DriverAction::EndTurn(Some(StopReason::TurnEnded)));
	assert_eq!(actions[5], DriverAction::Stop);
}

#[tokio::test]
async fn turn_can_end_without_a_reason() {
	let host = load_driver();

	let actions = output(&host, "end-silent").await.expect("the call works");

	assert_eq!(actions, [DriverAction::EndTurn(None)]);
}

#[tokio::test]
async fn update_that_does_not_decode_names_the_plugin_and_the_action() {
	let host = load_driver();

	let error = output(&host, r#"text first; raw {"kind": "session/messageChunk", "session": "session-1"}"#)
		.await
		.expect_err("the host refuses the update");

	let message = error.to_string();

	assert!(
		matches!(&error, CallError::InvalidAction { plugin, action: "emit", position: 2, .. } if plugin == "driver"),
		"{error}"
	);

	assert!(message.contains("driver") && message.contains("emit") && message.contains("does not decode"), "{message}");

	let after = output(&host, "text after")
		.await
		.expect("the host and the plugin keep answering");

	assert_eq!(after, [chunk("after")]);
	assert_eq!(driver(&host).instantiation_count(), 1, "the instance stays after an action that is refused");
}

#[tokio::test]
async fn text_that_is_not_json_is_refused() {
	let message = refused_update(&json!("not an update")).await;

	assert!(message.contains("does not decode"), "{message}");
}

#[tokio::test]
async fn update_of_another_session_is_refused() {
	let update = json!({
		"kind": "session/messageChunk",
		"session": "session-2",
		"message": "reply",
		"role": "assistant",
		"content": { "type": "text", "text": "hello" },
	});

	let message = refused_update(&update).await;

	assert!(message.contains("session-2") && message.contains("session-1"), "{message}");
}

#[tokio::test]
async fn kinds_that_the_host_keeps_are_refused() {
	let turn = json!({ "kind": "session/turn", "session": "session-1", "state": "running" });
	let details = json!({ "kind": "session/details", "session": "session-1", "state": "working" });
	let error = json!({ "kind": "session/details", "session": "session-1", "error": null });
	let queue = json!({ "kind": "session/queue", "session": "session-1", "prompts": [] });
	let prompt = json!({ "kind": "session/queuedPrompt", "session": "session-1", "message": "message", "content": [] });

	let turn_message = refused_update(&turn).await;
	let details_message = refused_update(&details).await;
	let error_message = refused_update(&error).await;
	let queue_message = refused_update(&queue).await;
	let prompt_message = refused_update(&prompt).await;

	assert!(turn_message.contains("session/turn"), "{turn_message}");
	assert!(details_message.contains("state of the session"), "{details_message}");
	assert!(error_message.contains("its error"), "{error_message}");
	assert!(queue_message.contains("session/queue"), "{queue_message}");
	assert!(prompt_message.contains("session/queuedPrompt"), "{prompt_message}");
}

/// A plugin never answers an ask of its agent (D-0034). The driver interface
/// has no action that answers, and the host refuses an update that would.
#[tokio::test]
async fn a_plugin_cannot_answer_a_permission_request_or_a_question() {
	let request = json!({
		"kind": "session/permissionRequest",
		"session": "session-1",
		"request": "request",
		"title": "Run a command",
		"options": [],
		"status": "answered",
		"selectedOption": "allow",
	});

	let question = json!({
		"kind": "session/question",
		"session": "session-1",
		"question": "question",
		"title": "Go on?",
		"input": { "type": "confirmation" },
		"status": "answered",
		"answer": { "type": "confirmation", "confirmed": true },
	});

	let request_message = refused_update(&request).await;
	let question_message = refused_update(&question).await;

	assert!(request_message.contains("session/permissionRequest"), "{request_message}");
	assert!(question_message.contains("session/question"), "{question_message}");
}

#[tokio::test]
async fn message_that_says_that_another_session_wrote_it_is_refused() {
	let reason = refused_update(&json!({
		"kind": "session/message",
		"session": session(),
		"message": "message",
		"role": "user",
		"senders": [{ "session": "other", "purpose": "report" }],
	}))
	.await;

	assert!(reason.contains("which session wrote it"), "{reason}");
}

#[tokio::test]
async fn update_that_is_not_of_a_session_is_refused() {
	let message = refused_update(&json!({ "kind": "projects/snapshot", "projects": [] })).await;

	assert!(message.contains("projects/snapshot"), "{message}");
}

#[tokio::test]
async fn kind_that_the_host_does_not_know_is_refused() {
	let message = refused_update(&json!({ "kind": "session/later", "session": "session-1" })).await;

	assert!(message.contains("session/later"), "{message}");
}

#[tokio::test]
async fn details_that_the_driver_owns_pass() {
	let host = load_driver();
	let details =
		json!({ "kind": "session/details", "session": "session-1", "title": "A title", "agentSession": "a-1" });

	let actions = output(&host, &format!("raw {details}")).await.expect("the call works");

	let [DriverAction::Emit(update)] = actions.as_slice() else {
		panic!("one update: {actions:?}");
	};

	let Update::SessionDetails(update) = update.as_ref() else {
		panic!("an update of the details: {update:?}");
	};

	assert_eq!(update.title.as_deref(), Some("A title"));
}

/// The tool call that the host takes from a driver that gives it these texts.
async fn tool_call_taken(title: &str, command: &str) -> ToolCallUpdate {
	let host = load_driver();

	let update = json!({
		"kind": "session/toolCall",
		"session": "session-1",
		"toolCall": "run",
		"title": title,
		"command": { "text": command, "description": "Count" },
	});

	let actions = output(&host, &format!("raw {update}")).await.expect("the call works");

	let [DriverAction::Emit(update)] = actions.as_slice() else {
		panic!("one update: {actions:?}");
	};

	let Update::SessionToolCall(tool_call) = update.as_ref() else {
		panic!("an update of a tool call: {update:?}");
	};

	return tool_call.clone();
}

#[tokio::test]
async fn a_title_of_a_tool_call_over_4_kib_ends_with_an_ellipsis_and_the_command_stays_whole() {
	let limit = 4 * 1024;
	let whole = "a".repeat(limit);
	let long = "a".repeat(limit + 1);

	let kept = tool_call_taken(&whole, "ls").await;
	let shortened = tool_call_taken(&long, &long).await;

	assert_eq!(kept.title, Some(whole));
	assert_eq!(shortened.title, Some(format!("{}…", "a".repeat(limit - 3))));

	let command = shortened.command.expect("the tool call has its command");

	assert_eq!((command.text, command.characters_left_out), (long, None));
}

#[tokio::test]
async fn a_command_over_128_kib_says_how_many_characters_are_missing() {
	let limit = 128 * 1024;
	let whole = "a".repeat(limit);

	// Each character takes two bytes, so the limit falls inside the last one that would fit.
	let long = format!("a{}", "é".repeat(limit));
	let kept = format!("a{}", "é".repeat(limit / 2 - 1));

	let command = |text: String, characters_left_out| {
		return ToolCallCommand { text, description: Some("Count".to_owned()), characters_left_out };
	};

	assert_eq!(tool_call_taken("Count", &whole).await.command, Some(command(whole, None)));
	assert_eq!(tool_call_taken("Count", &long).await.command, Some(command(kept, Some(limit as u64 / 2 + 1))));
}

#[tokio::test]
async fn start_returns_the_launch_with_the_settings() {
	let plugins = Plugins::new();
	plugins.add_with("driver", DRIVER, driver_component());

	let mut host = plugins.load();
	host.configure(
		&Configuration::parse("[plugins.driver.settings]\nmodel = \"large\"\n").expect("a valid file"),
		&BTreeMap::new(),
	);

	let launch = within(driver(&host).start_session(&start("test", None)))
		.await
		.expect("the call works");

	let environment = BTreeMap::from(
		[
			("SETTING_effort", "1"),
			("SETTING_model", "large"),
			("TEST_AGENT", "test"),
			("TEST_FOLDER", "/projects/jade"),
		]
		.map(|(name, value)| return (name.to_owned(), value.to_owned())),
	);

	assert_eq!(launch.arguments, ["--session", "session-1"]);
	assert_eq!(launch.environment, environment);
	assert_eq!(launch.actions, [write("start session-1")]);
}

#[tokio::test]
async fn resumed_session_gets_the_agent_session() {
	let host = load_driver();

	let launch = within(driver(&host).start_session(&start("test", Some("agent-7"))))
		.await
		.expect("the call works");

	assert_eq!(launch.arguments, ["--session", "session-1", "--resume", "agent-7"]);
}

#[tokio::test]
async fn launch_with_a_variable_that_is_not_valid_is_refused() {
	let host = load_driver();

	let error = within(driver(&host).start_session(&start("bad-variable", None)))
		.await
		.expect_err("the host refuses the launch");

	assert!(matches!(&error, CallError::InvalidLaunch { plugin, .. } if plugin == "driver"), "{error}");
	assert!(error.to_string().contains("A=B"), "{error}");
}

#[tokio::test]
async fn agent_models_listing_starts_the_agent_of_the_manifest_with_what_the_driver_returns() {
	let host = load_driver();
	let plugin = driver(&host);

	let listing = within(plugin.list_models("test")).await.expect("the call works");
	let launch = plugin
		.driver_launch("test", &listing.arguments, &listing.environment)
		.expect("the plugin declares the agent");

	assert_eq!(launch.program, "test-agent");
	assert_eq!(launch.arguments, ["--list", "test"]);
	assert_eq!(launch.environment.get("TEST_AGENT").map(String::as_str), Some("test"));
	assert_eq!(listing.input, b"models\n");
}

#[tokio::test]
async fn agent_models_listing_with_a_variable_that_is_not_valid_is_refused() {
	let host = load_driver();

	let error = within(driver(&host).list_models("bad-variable"))
		.await
		.expect_err("the host refuses the listing");

	assert!(matches!(&error, CallError::InvalidLaunch { plugin, .. } if plugin == "driver"), "{error}");
}

#[tokio::test]
async fn agent_models_and_modes_come_from_the_line_that_holds_them() {
	let host = load_driver();
	let plugin = driver(&host);

	let offer = json!({
		"models": [{ "value": "large", "name": "Large", "efforts": [{ "value": "low", "name": "Low" }] }],
		"modes": [{ "value": "ask", "name": "Ask" }, { "value": "all", "name": "All", "unrestricted": true }],
		"defaultMode": "ask",
	});

	let before = within(plugin.on_listing_output("test", "starting"))
		.await
		.expect("the call works");

	let more = within(plugin.on_listing_output("test", "echo ask"))
		.await
		.expect("the call works");

	let listed = within(plugin.on_listing_output("test", &format!("offer {offer}")))
		.await
		.expect("the call works");

	let Some(ListingAnswer::Offer(listed)) = listed else {
		panic!("the line holds the offer: {listed:?}");
	};

	assert_eq!(before, None);
	assert_eq!(more, Some(ListingAnswer::Write(b"ask".to_vec())));
	assert_eq!(serde_json::to_value(&listed).expect("the offer encodes"), offer);
}

#[tokio::test]
async fn agent_models_that_do_not_decode_are_refused_and_the_instance_stays() {
	let host = load_driver();
	let plugin = driver(&host);

	within(plugin.list_models("test")).await.expect("the call works");

	let error = within(plugin.on_listing_output("test", r#"offer {"models": [{"value": 3}]}"#))
		.await
		.expect_err("the host refuses the offer");

	assert!(matches!(&error, CallError::InvalidOffer { plugin, .. } if plugin == "driver"), "{error}");
	assert!(!error.discards_instance());
	assert_eq!(plugin.instantiation_count(), 1);
}

#[tokio::test]
async fn commands_reach_the_driver() {
	let host = load_driver();
	let plugin = driver(&host);

	let commands = [
		DriverCommand::Prompt(vec![PromptContent::Text(TextContent::new("Hello"))]),
		DriverCommand::AnswerPermission {
			request: PermissionRequestIdentifier::new("request"),
			option: PermissionOptionIdentifier::new("allow"),
		},
		DriverCommand::AnswerQuestion {
			question: QuestionIdentifier::new("question"),
			answer: QuestionAnswer::Text(TextAnswer { text: "Jade".to_owned() }),
		},
		DriverCommand::ChangeConfiguration {
			option: ConfigurationOptionIdentifier::new("model"),
			value: ConfigurationOptionValue::Select(SelectValue { value: "large".to_owned() }),
		},
	];

	let expected = [
		"prompt Hello",
		"permission request allow",
		r#"question question {"type":"text","text":"Jade"}"#,
		r#"configure model {"type":"select","value":"large"} session-1"#,
	];

	for (command, line) in commands.iter().zip(expected) {
		let actions = within(plugin.on_command(&session(), command)).await.expect("the call works");

		assert_eq!(actions, [write(line)]);
	}

	let cancel = within(plugin.on_command(&session(), &DriverCommand::Cancel))
		.await
		.expect("the call works");

	assert_eq!(cancel, [write("cancel"), DriverAction::EndTurn(Some(StopReason::Cancelled))]);
}

#[tokio::test]
async fn exit_reaches_the_driver() {
	let host = load_driver();
	let plugin = driver(&host);

	let failed = within(plugin.on_exit(&session(), Some(1))).await.expect("the call works");
	let signalled = within(plugin.on_exit(&session(), None)).await.expect("the call works");
	let succeeded = within(plugin.on_exit(&session(), Some(0))).await.expect("the call works");

	assert_eq!(failed, [DriverAction::EndTurn(Some(StopReason::AgentExited))]);
	assert_eq!(signalled, [DriverAction::EndTurn(Some(StopReason::AgentExited))]);
	assert_eq!(succeeded, []);
}

#[tokio::test]
async fn instance_keeps_the_state_of_each_session() {
	let host = load_driver();
	let plugin = driver(&host);
	let other = SessionIdentifier::new("session-2");

	let first = output(&host, "count").await.expect("the call works");
	let second = output(&host, "count").await.expect("the call works");
	let elsewhere = within(plugin.on_output(&other, "text in another session"))
		.await
		.expect("the call works");

	assert_eq!(first, [chunk("1")]);
	assert_eq!(second, [chunk("2")]);
	assert!(
		matches!(elsewhere.as_slice(), [DriverAction::Emit(update)] if matches!(update.as_ref(), Update::SessionMessageChunk(chunk) if chunk.session == other))
	);
}

#[tokio::test]
async fn driver_reaches_no_program() {
	let host = load_driver();

	let actions = output(&host, "find sh").await.expect("the call works");

	assert_eq!(actions, [chunk("nothing")]);
}

#[tokio::test]
async fn driver_that_traps_loses_its_instance() {
	let host = load_driver();

	let error = output(&host, "trap").await.expect_err("the call traps");
	let after = output(&host, "count").await.expect("a new instance answers");

	assert!(matches!(error, CallError::Trapped { .. }), "{error}");
	assert_eq!(after, [chunk("1")]);
	assert_eq!(driver(&host).instantiation_count(), 2);
}

#[tokio::test]
async fn plugin_without_a_driver_has_none_to_call() {
	let plugins = Plugins::new();
	plugins.add_with("behavior", &DRIVER.replace("exports = [\"driver\"]\n", ""), behavior_component());

	let host = plugins.load();

	let plugin = host.plugin("driver").expect("the plugin loaded");
	let error = within(plugin.on_output(&session(), "text hello"))
		.await
		.expect_err("there is no driver");

	assert!(matches!(&error, CallError::NoDriver { identifier } if identifier == "driver"), "{error}");
}

#[test]
fn component_without_the_driver_its_manifest_declares_does_not_load() {
	let plugins = Plugins::new();
	plugins.add_with("behavior", DRIVER, behavior_component());

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(matches!(&failure.error, LoadError::MissingExport { interface, .. } if interface == "driver"), "{failure}");
}

#[tokio::test]
async fn detection_gets_the_settings() {
	let plugins = Plugins::new();
	plugins.add_with("behavior", &DRIVER.replace("exports = [\"driver\"]\n", ""), behavior_component());

	let mut host = plugins.load();
	host.configure(
		&Configuration::parse("[plugins.driver.settings]\neffort = 3\n").expect("a valid file"),
		&BTreeMap::new(),
	);

	let status = within(loaded(&host, "driver").detect("settings"))
		.await
		.expect("the call works");

	assert_eq!(status.version.as_deref(), Some("model=small,effort=3"));
	assert!(matches!(status.support, VersionSupport::Supported));
}

#[tokio::test]
async fn detection_says_when_the_version_is_not_supported() {
	let plugins = Plugins::new();
	plugins.add_with("behavior", &DRIVER.replace("exports = [\"driver\"]\n", ""), behavior_component());

	let host = plugins.load();

	let status = within(loaded(&host, "driver").detect("old")).await.expect("the call works");

	assert_eq!(status.version.as_deref(), Some("0.1.0"));
	assert!(
		matches!(&status.support, VersionSupport::Unsupported(hint) if hint == "Update the agent to 1.0.0 or later."),
		"{:?}",
		status.support
	);
}
