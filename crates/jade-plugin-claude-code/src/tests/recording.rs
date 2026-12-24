//! Recordings of Claude Code, and the way to play them through a session.
//!
//! A recording is a file of `recordings/<name>.jsonl`, one event for each line:
//!
//! - `{"start": {"agentSession": null}}` starts the session, or resumes it.
//!   A `plan` beside `agentSession` is the plan that the host stored for a
//!   session that resumes, and none is a plan with no entries. A `model` is
//!   the `ModelChoice` that the person picked for a new session, and a `mode`
//!   the permission mode. The expected `arguments`, `environment` and `actions` are what the driver asks the
//!   host.
//! - `{"line": {...}}` is a line that Claude Code printed, as JSON.
//! - `{"command": ...}` is a command of the person, and `sent` is the frame
//!   that a working client wrote to Claude Code for it.
//! - `{"exit": 0}` is the end of the process.
//!
//! Each event has the `actions` that the driver must return for it. Run the
//! tests with `JADE_BLESS_RECORDINGS=1` to write them again after a change of
//! the driver, and read the diff.

use crate::action::Action;
use crate::action::Launch;
use crate::command::Command;
use crate::session::Session;
use jade_protocol::ModelChoice;
use jade_protocol::Plan;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

/// The recordings, by file name without the extension.
pub const RECORDINGS: [&str; 14] = [
	"reply-with-tool",
	"permission-allowed",
	"permission-refused",
	"question",
	"edits-and-plan",
	"cancelled",
	"cancelled-while-asking",
	"cancelled-while-running",
	"not-signed-in",
	"settings-and-title",
	"resumed",
	"two-step-plan",
	"resumed-plan",
	"effort",
];

/// An event of a recording and what the driver did for it.
pub struct Step {
	pub event: Value,
	pub actions: Vec<Action>,
}

/// Every action of the steps, in order.
pub fn actions(steps: &[Step]) -> Vec<&Action> {
	return steps.iter().flat_map(|step| return step.actions.iter()).collect();
}

/// The first step whose event holds `member` with a line of the frame `kind`.
pub fn line_step<'a>(steps: &'a [Step], kind: &str) -> &'a Step {
	return steps
		.iter()
		.find(|step| return step.event.pointer("/line/type").and_then(Value::as_str) == Some(kind))
		.unwrap_or_else(|| panic!("a line of kind {kind}"));
}

fn path(name: &str) -> PathBuf {
	return PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("recordings")
		.join(format!("{name}.jsonl"));
}

/// Plays the events of a recording through a new session.
pub fn play(name: &str) -> Vec<Step> {
	let text = fs::read_to_string(path(name)).expect("the recording exists");
	let mut session = Session::new("session-1");
	let mut steps = Vec::new();

	for line in text.lines().filter(|line| return !line.trim().is_empty()) {
		let event: Value = serde_json::from_str(line).expect("an event is JSON");
		let actions = apply(&mut session, &event);

		steps.push(Step { event, actions });
	}

	return steps;
}

/// A session that played the events of a recording before the first one that
/// holds `member`.
pub fn play_until(name: &str, member: &str) -> Session {
	let text = fs::read_to_string(path(name)).expect("the recording exists");
	let mut session = Session::new("session-1");

	let events = text
		.lines()
		.map(|line| return serde_json::from_str::<Value>(line).expect("an event is JSON"))
		.take_while(|event| return event.pointer(member).is_none());

	for event in events {
		apply(&mut session, &event);
	}

	return session;
}

fn apply(session: &mut Session, event: &Value) -> Vec<Action> {
	if let Some(start) = event.get("start") {
		return start_session(session, start).actions;
	}

	if let Some(line) = event.get("line") {
		return session.on_output(&line.to_string());
	}

	if let Some(command) = event.get("command") {
		let command: Command = serde_json::from_value(command.clone()).expect("a command of the driver");

		return session.on_command(command);
	}

	if event.get("exit").is_some() {
		return session.on_exit();
	}

	panic!("an event with no start, line, command or exit: {event}");
}

/// Starts `session` as the `start` member of an event says.
fn start_session(session: &mut Session, start: &Value) -> Launch {
	let agent_session = start.get("agentSession").and_then(Value::as_str);
	let plan: Plan = start
		.get("plan")
		.map_or_default(|plan| return serde_json::from_value(plan.clone()).expect("a plan"));

	let model: Option<ModelChoice> = start
		.get("model")
		.map(|model| return serde_json::from_value(model.clone()).expect("a model"));

	let mode = start.get("mode").and_then(Value::as_str);

	return session.start(agent_session, plan.entries, model.as_ref(), mode);
}

/// What the session asked of the host when it started.
pub fn start_launch(name: &str) -> Launch {
	let text = fs::read_to_string(path(name)).expect("the recording exists");
	let event: Value = serde_json::from_str(text.lines().next().expect("a first event")).expect("an event is JSON");

	return start_session(&mut Session::new("session-1"), &event["start"]);
}

/// Writes the expected actions of every recording again.
pub fn bless(name: &str) {
	let mut lines = Vec::new();

	for step in play(name) {
		let mut event = step.event;
		let object = event.as_object_mut().expect("an event is an object");

		object.insert("actions".to_owned(), serde_json::to_value(&step.actions).expect("actions encode"));

		if object.contains_key("start") {
			let launch = start_launch(name);

			object.insert("arguments".to_owned(), json!(launch.arguments));
			object.insert("environment".to_owned(), json!(launch.environment));
		}

		lines.push(serde_json::to_string(&event).expect("an event encodes"));
	}

	lines.push(String::new());
	fs::write(path(name), lines.join("\n")).expect("the recording can be written");
}
