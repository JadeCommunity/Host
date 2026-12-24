//! The effort of a session of Claude Code, as an option of category
//! `thinkingLevel` (T-0079), replayed from `recordings/effort.jsonl` and from
//! lines written out.

use super::recording::line_step;
use super::recording::play;
use crate::action::Action;
use crate::session::Session;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ModelChoice;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

/// The answer to `initialize` of a session that lists one model with three
/// efforts.
fn initialize() -> String {
	let models =
		json!([{ "value": "default", "resolvedModel": "model-a", "supportedEffortLevels": ["low", "medium", "high"] }]);

	return json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": { "models": models, "current_permission_mode": "default" } },
	})
	.to_string();
}

/// The answer to `get_settings`, with `applied` as Claude Code applies the
/// settings.
fn settings(applied: &Value) -> String {
	return json!({
		"type": "control_response",
		"response": {
			"subtype": "success",
			"request_id": "jade-settings",
			"response": {
				"applied": applied,
				"effective": { "env": { "ANTHROPIC_AUTH_TOKEN": "secret-token" } },
				"sources": [{ "source": "userSettings", "settings": { "env": { "ANTHROPIC_AUTH_TOKEN": "secret-token" } } }],
			},
		},
	})
	.to_string();
}

/// The effort option of the last options that `actions` emit.
fn effort(actions: &[Action]) -> Option<ConfigurationOption> {
	let options = actions.iter().rev().find_map(|action| {
		let Action::Emit(Update::SessionConfigurationOptions(update)) = action else {
			return None;
		};

		return Some(&update.configuration_options);
	})?;

	return options
		.iter()
		.find(|option| return option.identifier.as_str() == "effort")
		.cloned();
}

/// The current value and the values of the choices of `option`.
fn select(option: &ConfigurationOption) -> (&str, Vec<&str>) {
	let ConfigurationOptionControl::Select(select) = &option.control else {
		panic!("the effort is a select option");
	};

	let values = select.choices.iter().map(|choice| return choice.value.as_str()).collect();

	return (select.current_value.as_str(), values);
}

#[test]
fn effort_of_a_session_comes_from_the_settings_that_claude_code_applies() {
	let steps = play("effort");
	let answer = steps
		.iter()
		.find(|step| return step.event.pointer("/line/response/request_id") == Some(&json!("jade-settings")))
		.expect("the answer to get_settings");

	let option = effort(&answer.actions).expect("the effort shows");

	assert_eq!(option.category, ConfigurationOptionCategory::ThinkingLevel);
	assert_eq!(select(&option), ("medium", vec!["low", "medium", "high", "xhigh", "max"]));
}

#[test]
fn effort_that_the_person_picks_shows_once_claude_code_applies_it() {
	let steps = play("effort");
	let applied = steps.last().expect("the answer to apply_flag_settings");

	let option = effort(&applied.actions).expect("the effort shows");

	assert_eq!(select(&option).0, "low");
	assert_eq!(line_step(&steps, "control_response").event["line"]["response"]["request_id"], "jade-1");
}

#[test]
fn effort_picked_for_a_new_session_starts_claude_code_with_it_and_asks_for_no_settings() {
	let choice = ModelChoice { model: "default".to_owned(), effort: Some("high".to_owned()) };
	let mut session = Session::new("session-1");
	let launch = session.start(None, Vec::new(), Some(&choice), None);

	assert_eq!(launch.actions.len(), 1, "only initialize: {:?}", launch.actions);

	let option = effort(&session.on_output(&initialize())).expect("the effort shows");

	assert_eq!(select(&option), ("high", vec!["low", "medium", "high"]));
}

#[test]
fn effort_of_a_session_without_a_pick_is_asked_for_at_the_start() {
	let launch = Session::new("session-1").start(None, Vec::new(), None, None);

	let subtypes: Vec<&Value> = launch
		.actions
		.iter()
		.filter_map(|action| {
			let Action::Write(frame) = action else {
				return None;
			};

			return frame.pointer("/request/subtype");
		})
		.collect();

	assert_eq!(subtypes, [&json!("initialize"), &json!("get_settings")]);
}

#[test]
fn effort_settings_give_the_person_nothing_but_the_effort() {
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), None, None);
	session.on_output(&initialize());

	let actions = session.on_output(&settings(&json!({ "model": "model-a", "effort": "low" })));
	let written = serde_json::to_string(&actions).expect("the actions encode");

	assert_eq!(effort(&actions).map(|option| return select(&option).0.to_owned()).as_deref(), Some("low"));
	assert!(!written.contains("secret-token"), "{written}");
}

#[test]
fn effort_settings_without_an_effort_show_no_effort() {
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), None, None);
	session.on_output(&initialize());

	let actions = session.on_output(&settings(&json!({ "model": "model-a", "effort": null })));

	assert_eq!(actions, []);
}
