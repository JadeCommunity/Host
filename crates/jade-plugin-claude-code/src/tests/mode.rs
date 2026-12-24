//! A session that starts in the permission mode that the person picked
//! (T-0152).

use crate::action::Action;
use crate::command::Command;
use crate::session::Session;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ModelChoice;
use jade_protocol::PromptContent;
use jade_protocol::TextContent;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

/// The arguments of a session that starts with `model` in `mode`, after the
/// ones that every session has.
fn picked_arguments(model: Option<&ModelChoice>, mode: Option<&str>) -> Vec<String> {
	let plain = Session::new("session-1").start(None, Vec::new(), None, None);
	let picked = Session::new("session-1").start(None, Vec::new(), model, mode);

	return picked.arguments[plain.arguments.len()..].to_vec();
}

/// What `actions` write to Claude Code: the subtype of each control request,
/// and the type of any other frame.
fn written(actions: &[Action]) -> Vec<Value> {
	return actions
		.iter()
		.filter_map(|action| {
			let Action::Write(frame) = action else {
				return None;
			};

			return frame.pointer("/request/subtype").or_else(|| return frame.get("type")).cloned();
		})
		.collect();
}

/// The mode that the last options of `actions` show, with the values that the
/// person can pick.
fn shown_mode(actions: &[Action]) -> Option<(String, Vec<String>)> {
	let options = actions.iter().rev().find_map(|action| {
		let Action::Emit(Update::SessionConfigurationOptions(update)) = action else {
			return None;
		};

		return Some(&update.configuration_options);
	})?;

	let mode = options
		.iter()
		.find(|option| return option.identifier.as_str() == "permissionMode")?;

	let ConfigurationOptionControl::Select(select) = &mode.control else {
		return None;
	};

	let values = select.choices.iter().map(|choice| return choice.value.clone()).collect();

	return Some((select.current_value.clone(), values));
}

fn initialize(mode: &str) -> String {
	return json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": { "models": [], "current_permission_mode": mode } },
	})
	.to_string();
}

#[test]
fn mode_of_a_new_session_holds_from_the_start_of_the_process() {
	assert_eq!(picked_arguments(None, Some("plan")), ["--permission-mode", "plan"]);
	assert_eq!(picked_arguments(None, None), [] as [&str; 0]);
}

/// The settings of the person can name another default, so the driver says it.
#[test]
fn mode_default_goes_to_claude_code_too() {
	assert_eq!(picked_arguments(None, Some("default")), ["--permission-mode", "default"]);
}

#[test]
fn mode_goes_with_the_model_and_the_effort_of_the_person() {
	let choice = ModelChoice { model: "haiku".to_owned(), effort: Some("low".to_owned()) };

	assert_eq!(
		picked_arguments(Some(&choice), Some("acceptEdits")),
		["--model", "haiku", "--effort", "low", "--permission-mode", "acceptEdits"]
	);
}

/// The first prompt can come before Claude Code answered anything. Nothing about
/// the mode is left to write then: the process already runs in it.
#[test]
fn mode_needs_no_request_before_the_first_prompt() {
	let mut session = Session::new("session-1");
	let launch = session.start(None, Vec::new(), None, Some("plan"));

	let prompt = vec![PromptContent::Text(TextContent::new("Hello"))];
	let mut actions = launch.actions;

	actions.extend(session.on_command(Command::Prompt(prompt)));

	assert!(launch.arguments.ends_with(&["--permission-mode".to_owned(), "plan".to_owned()]));
	assert_eq!(written(&actions), [json!("initialize"), json!("get_settings"), json!("user")]);
}

#[test]
fn mode_of_a_new_session_shows_in_its_options() {
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), None, Some("plan"));

	let actions = session.on_output(&initialize("plan"));
	let (current, values) = shown_mode(&actions).expect("the mode shows");

	assert_eq!(current, "plan");
	assert_eq!(values, ["default", "acceptEdits", "plan"]);
}

#[test]
fn mode_that_asks_nothing_says_so_in_the_options_of_the_session() {
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), None, Some("bypassPermissions"));

	let actions = session.on_output(&initialize("bypassPermissions"));
	let written = serde_json::to_value(&actions).expect("the actions encode");
	let choices = written.pointer("/0/emit/configurationOptions/0/control/choices");
	let unrestricted: Vec<Option<&Value>> = choices
		.and_then(Value::as_array)
		.expect("the choices of the mode")
		.iter()
		.map(|choice| return choice.get("unrestricted"))
		.collect();

	assert_eq!(shown_mode(&actions).map(|(current, _)| return current).as_deref(), Some("bypassPermissions"));
	assert_eq!(unrestricted, [None, None, None, Some(&json!(true))]);
}
