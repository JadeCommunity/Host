//! The listing of what Claude Code offers: its models (T-0078), with the effort
//! that each one starts on (T-0088), and its permission modes (T-0152), replayed
//! from `recordings/models.jsonl`.
//!
//! The first event, `{"listing": {}}`, holds the `arguments` and the `input`
//! that the driver gives the host for the run. Each later event is a `line`
//! that Claude Code printed, with the `offer` that the driver reads from it,
//! or null for none. One reading reads the lines in order, as in a run. Run
//! the tests with `JADE_BLESS_RECORDINGS=1` to write the expected members
//! again, and read the diff.

use crate::listing::Reading;
use crate::listing::listing;
use jade_protocol::AgentOffer;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn path() -> PathBuf {
	return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("recordings/models.jsonl");
}

fn events() -> Vec<Value> {
	return fs::read_to_string(path())
		.expect("the recording exists")
		.lines()
		.filter(|line| return !line.trim().is_empty())
		.map(|line| return serde_json::from_str(line).expect("an event is JSON"))
		.collect();
}

/// What the driver gives for `event`: the listing for the first event, and
/// the offer that `reading` reads from a line for the others.
fn expected_members(event: &Value, reading: &mut Reading) -> Vec<(&'static str, Value)> {
	if event.get("listing").is_some() {
		let listing = listing();

		return vec![("arguments", json!(listing.arguments)), ("input", json!(listing.input))];
	}

	let line = event.get("line").expect("an event with a line").to_string();

	return vec![("offer", json!(reading.read(&line)))];
}

/// What the driver reads from the lines of the recording, read in order.
fn recorded_offer() -> AgentOffer {
	let mut reading = Reading::default();
	let mut listed = None;

	for line in events().iter().filter_map(|event| return event.get("line")) {
		listed = reading.read(&line.to_string()).or(listed);
	}

	return listed.expect("the answer to initialize holds the offer");
}

/// The offer of a Claude Code that starts in `mode` when nobody picks one.
fn offer_with_default_mode(mode: &Value) -> AgentOffer {
	let line = json!({
		"type": "control_response",
		"response": {
			"subtype": "success",
			"request_id": "jade-1",
			"response": { "models": [], "current_permission_mode": mode },
		},
	});

	return Reading::default()
		.read(&line.to_string())
		.expect("the answer to initialize holds the offer");
}

/// The value of each mode of `offer`, with whether the agent asks nothing in it.
fn modes(offer: &AgentOffer) -> Vec<(&str, bool)> {
	return offer
		.modes
		.iter()
		.map(|mode| return (mode.value.as_str(), mode.unrestricted))
		.collect();
}

/// The answer to `get_settings`, with `effort` as the effort that applies, and
/// the person's variables and tokens as Claude Code gives them.
fn settings(effort: &str) -> String {
	let secrets = json!({ "env": { "ANTHROPIC_AUTH_TOKEN": "secret-token" } });

	return json!({
		"type": "control_response",
		"response": {
			"subtype": "success",
			"request_id": "jade-settings",
			"response": {
				"applied": { "model": "model-a", "effort": effort },
				"effective": secrets,
				"sources": [{ "source": "userSettings", "settings": secrets }],
			},
		},
	})
	.to_string();
}

/// The answer to `initialize`, with `models`.
fn initialize(models: &Value) -> String {
	return json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": { "models": models } },
	})
	.to_string();
}

#[test]
fn models_of_the_recording_are_the_ones_that_the_driver_reads() {
	let mut events = events();
	let mut reading = Reading::default();

	if std::env::var_os("JADE_BLESS_RECORDINGS").is_some() {
		let mut lines = Vec::with_capacity(events.len() + 1);

		for event in &mut events {
			for (member, value) in expected_members(event, &mut reading) {
				event[member] = value;
			}

			lines.push(event.to_string());
		}

		lines.push(String::new());
		fs::write(path(), lines.join("\n")).expect("the recording can be written");

		return;
	}

	for (index, event) in events.iter().enumerate() {
		for (member, value) in expected_members(event, &mut reading) {
			assert_eq!(event.get(member), Some(&value), "event {index}, {member}");
		}
	}
}

#[test]
fn models_of_the_recording_are_the_five_of_claude_code_with_their_efforts() {
	let listed = recorded_offer().models;

	let values: Vec<&str> = listed.iter().map(|model| return model.value.as_str()).collect();
	let efforts: Vec<&str> = listed[0].efforts.iter().map(|effort| return effort.value.as_str()).collect();

	assert_eq!(values, ["default", "opus", "fable", "sonnet", "haiku"]);
	assert_eq!(listed[0].name, "Default (recommended)");
	assert_eq!(efforts, ["low", "medium", "high", "xhigh", "max"]);
	assert_eq!(listed[0].efforts[0].name, "Low");
}

/// The person set no effort in Claude Code, which then applies its own,
/// medium, to every model.
#[test]
fn models_of_the_recording_start_on_the_effort_that_claude_code_applies() {
	let defaults: Vec<Option<String>> = recorded_offer()
		.models
		.into_iter()
		.map(|model| return model.default_effort)
		.collect();

	assert_eq!(defaults, vec![Some("medium".to_owned()); 5]);
}

#[test]
fn models_are_asked_for_after_the_settings() {
	let subtypes: Vec<Value> = listing()
		.input
		.iter()
		.map(|frame| return frame["request"]["subtype"].clone())
		.collect();

	assert_eq!(subtypes, [json!("get_settings"), json!("initialize")]);
}

#[test]
fn models_start_on_the_effort_that_applies_only_where_they_offer_it() {
	let models = json!([
		{ "value": "large", "supportedEffortLevels": ["low", "high", "max"] },
		{ "value": "small", "supportedEffortLevels": ["low", "high"] },
		{ "value": "local" },
	]);

	let mut reading = Reading::default();

	assert_eq!(reading.read(&settings("max")), None, "the settings hold no models");

	let listed = reading.read(&initialize(&models)).expect("the answer holds the models").models;
	let defaults: Vec<Option<&str>> = listed.iter().map(|model| return model.default_effort.as_deref()).collect();

	assert_eq!(defaults, [Some("max"), None, None]);
}

#[test]
fn models_without_an_answer_to_get_settings_have_no_default_effort() {
	let models = json!([{ "value": "large", "supportedEffortLevels": ["low", "high"] }]);
	let listed = Reading::default()
		.read(&initialize(&models))
		.expect("the answer holds the models")
		.models;

	assert_eq!(listed[0].default_effort, None);
}

#[test]
fn models_carry_nothing_of_the_settings_but_the_effort() {
	let models = json!([{ "value": "large", "supportedEffortLevels": ["low", "high"] }]);
	let mut reading = Reading::default();

	reading.read(&settings("high"));

	let listed = reading.read(&initialize(&models)).expect("the answer holds the models").models;
	let written = serde_json::to_string(&listed).expect("the models encode");

	assert_eq!(listed[0].default_effort.as_deref(), Some("high"));
	assert!(!written.contains("secret-token"), "{written}");
}

#[test]
fn models_come_from_no_other_line() {
	let lines = [
		"not json",
		r#"{"type":"system","subtype":"init","session_id":"s"}"#,
		r#"{"type":"control_response","response":{"subtype":"success","request_id":"jade-7","response":{"models":[{"value":"opus"}]}}}"#,
		r#"{"type":"control_response","response":{"subtype":"error","request_id":"jade-1","error":"no"}}"#,
	];

	for line in lines {
		assert_eq!(Reading::default().read(line), None, "{line}");
	}
}

#[test]
fn models_without_effort_levels_offer_no_effort() {
	let line = r#"{"type":"control_response","response":{"subtype":"success","request_id":"jade-1","response":{"models":[{"value":"local"}]}}}"#;
	let listed = Reading::default().read(line).expect("the answer holds the models").models;

	assert_eq!(listed.len(), 1);
	assert_eq!(listed[0].name, "local");
	assert_eq!(listed[0].efforts, []);
}

#[test]
fn modes_of_the_recording_are_the_ones_of_the_option_with_the_one_that_claude_code_started_in() {
	let offer = recorded_offer();

	assert_eq!(modes(&offer), [("default", false), ("acceptEdits", false), ("plan", false)]);
	assert_eq!(offer.modes[2].name, "Plan");
	assert_eq!(offer.default_mode.as_deref(), Some("default"));
}

#[test]
fn modes_have_the_default_that_the_person_set_in_claude_code() {
	let offer = offer_with_default_mode(&json!("plan"));

	assert_eq!(modes(&offer), [("default", false), ("acceptEdits", false), ("plan", false)]);
	assert_eq!(offer.default_mode.as_deref(), Some("plan"));
}

/// The person can make a mode that Jade does not offer the default of Claude
/// Code. It shows, and the one that asks nothing says so.
#[test]
fn modes_show_the_default_of_the_person_that_is_not_among_them() {
	let bypass = offer_with_default_mode(&json!("bypassPermissions"));
	let later = offer_with_default_mode(&json!("aModeOfALaterVersion"));

	assert_eq!(modes(&bypass)[3..], [("bypassPermissions", true)]);
	assert_eq!(bypass.default_mode.as_deref(), Some("bypassPermissions"));
	assert_eq!(modes(&later)[3..], [("aModeOfALaterVersion", false)]);
}

#[test]
fn modes_have_no_default_when_claude_code_does_not_say_its_mode() {
	let offer = offer_with_default_mode(&Value::Null);

	assert_eq!(offer.modes.len(), 3);
	assert_eq!(offer.default_mode, None);
}
