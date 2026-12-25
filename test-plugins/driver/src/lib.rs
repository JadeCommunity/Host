//! A driver for the tests of the plugin host in `jade-host`. It speaks a
//! protocol made for the tests, and builds its JSON with the types of
//! `jade-protocol`, as a plugin written in Rust does.
//!
//! `start` returns the arguments `--session` and the session, then `--resume`
//! and the agent's session when the session resumes. Its variables are
//! `TEST_AGENT`, `TEST_FOLDER`, and `SETTING_<key>` for each setting. Its one
//! action writes `start` and the session. The agent `bad-variable` gets a
//! variable whose name holds `=`.
//!
//! A line of output holds instructions separated by `;`, and each one becomes
//! one action, in order:
//!
//! - `text <words>` emits the words as a chunk of the message `reply`.
//! - `count` emits, as a chunk, how many lines the session has had.
//! - `find <program>` emits, as a chunk, what `programs.find` returned.
//! - `echo <words>` writes the words and a line feed.
//! - `ask` asks for permission, and `question` asks a question.
//! - `end` ends the turn, and `end-silent` ends it with no reason.
//! - `sign-in <hint>` says that the agent needs a sign-in, with the hint.
//! - `stop` stops the process.
//! - `raw <json>` emits the JSON as it is.
//! - `trap` panics.
//!
//! A command becomes a line written to the agent. `cancel` also ends the turn
//! as cancelled. `on-exit` with a code other than 0 ends the turn as the agent
//! having exited.
//!
//! A listing runs with the arguments `--list` and the agent, the
//! variable `TEST_AGENT` and the input `models`. The agent `bad-variable`
//! gets a variable whose name holds `=`. A line `offer <json>` gives the
//! JSON as the offer, as it is, a line `echo <text>` writes the text to the
//! agent, and any other line gives nothing.

use bindings::exports::jade::host::agents;
use bindings::exports::jade::host::driver::Action;
use bindings::exports::jade::host::driver::Command;
use bindings::exports::jade::host::driver::Guest;
use bindings::exports::jade::host::driver::Launch;
use bindings::exports::jade::host::driver::Listing;
use bindings::exports::jade::host::driver::ListingAnswer;
use bindings::exports::jade::host::driver::SessionStart;
use bindings::exports::jade::host::driver::Variable;
use bindings::jade::host::programs;
use bindings::jade::host::settings::Setting;
use bindings::jade::host::settings::Value;
use jade_protocol::ContentBlock;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PermissionOption;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PromptContent;
use jade_protocol::Question;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionStatus;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::TextInput;
use jade_protocol::Update;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Bindings generated from `wit/host.wit`, for the `driver-entry` world.
// wit-bindgen generates `unsafe` glue that the component model needs, and a
// `Vec::from_raw_parts` call that clippy flags. Both stay inside this module.
#[allow(unsafe_code, clippy::same_length_and_capacity)]
pub mod bindings {
	wit_bindgen::generate!({
		path: "../../wit",
		world: "driver-entry",
		pub_export_macro: true,
	});
}

thread_local! {
	/// How many lines each session has had. The instance keeps it between calls.
	static LINES: RefCell<BTreeMap<String, u32>> = const { RefCell::new(BTreeMap::new()) };
}

struct Plugin;

impl agents::Guest for Plugin {
	fn detect(_agent: String, _settings: Vec<Setting>) -> agents::Status {
		return agents::Status { version: None, sign_in: agents::SignIn::Unknown, support: agents::Support::Supported };
	}
}

impl Guest for Plugin {
	fn start(session: SessionStart) -> Launch {
		let mut arguments = vec!["--session".to_owned(), session.session.clone()];

		if let Some(agent_session) = &session.agent_session {
			arguments.extend(["--resume".to_owned(), agent_session.clone()]);
		}

		let mut environment = vec![variable("TEST_AGENT", &session.agent), variable("TEST_FOLDER", &session.folder)];
		environment.extend(
			session
				.settings
				.iter()
				.map(|setting| return variable(&format!("SETTING_{}", setting.key), &describe(&setting.value))),
		);

		if session.agent == "bad-variable" {
			environment.push(variable("A=B", "value"));
		}

		let actions = vec![Action::Write(format!("start {}\n", session.session).into_bytes())];

		return Launch { arguments, environment, actions };
	}

	fn on_output(session: String, line: String) -> Vec<Action> {
		let count = LINES.with_borrow_mut(|lines| {
			let count = lines.entry(session.clone()).or_default();
			*count += 1;

			return *count;
		});

		return line
			.split(';')
			.map(str::trim)
			.filter(|instruction| return !instruction.is_empty())
			.map(|instruction| return translate(&session, instruction, count))
			.collect();
	}

	fn on_command(session: String, command: Command) -> Vec<Action> {
		return match command {
			Command::Prompt(json) => {
				let prompt: Vec<PromptContent> = serde_json::from_str(&json).expect("the host sends a prompt");
				let text: Vec<&str> = prompt
					.iter()
					.filter_map(|content| {
						return match content {
							PromptContent::Text(text) => Some(text.text.as_str()),
							PromptContent::Image(_) | PromptContent::Unknown(_) => None,
						};
					})
					.collect();

				vec![write(&format!("prompt {}", text.join(" ")))]
			}
			Command::Cancel => vec![write("cancel"), end_turn(Some(&StopReason::Cancelled))],
			Command::AnswerPermission(answer) => {
				vec![write(&format!("permission {} {}", answer.request, answer.option))]
			}
			Command::AnswerQuestion(answer) => vec![write(&format!("question {} {}", answer.question, answer.answer))],
			Command::ChangeConfiguration(change) => {
				vec![write(&format!("configure {} {} {session}", change.option, change.value))]
			}
		};
	}

	fn on_exit(session: String, code: Option<i32>) -> Vec<Action> {
		LINES.with_borrow_mut(|lines| return lines.remove(&session));

		if code == Some(0) {
			return Vec::new();
		}

		return vec![end_turn(Some(&StopReason::AgentExited))];
	}

	fn list_models(agent: String, _settings: Vec<Setting>) -> Listing {
		let mut environment = vec![variable("TEST_AGENT", &agent)];

		if agent == "bad-variable" {
			environment.push(variable("A=B", "value"));
		}

		return Listing { arguments: vec!["--list".to_owned(), agent], environment, input: b"models\n".to_vec() };
	}

	fn on_listing_output(_agent: String, line: String) -> Option<ListingAnswer> {
		return match line.split_once(' ')? {
			("offer", offer) => Some(ListingAnswer::Offer(offer.to_owned())),
			("echo", text) => Some(ListingAnswer::Write(text.as_bytes().to_vec())),
			_ => None,
		};
	}
}

fn translate(session: &str, instruction: &str, count: u32) -> Action {
	let (name, rest) = instruction.split_once(' ').unwrap_or((instruction, ""));

	return match name {
		"text" => chunk(session, rest),
		"count" => chunk(session, &count.to_string()),
		"find" => chunk(session, &programs::find(rest).unwrap_or_else(|| return "nothing".to_owned())),
		"echo" => write(rest),
		"ask" => Action::AskPermission(json(&permission_request())),
		"question" => Action::AskQuestion(json(&question())),
		"end" => end_turn(Some(&StopReason::TurnEnded)),
		"end-silent" => end_turn(None),
		"sign-in" => Action::SignInRequired(rest.to_owned()),
		"stop" => Action::Stop,
		"raw" => Action::Emit(rest.to_owned()),
		"trap" => panic!("the line asked for a trap"),
		other => chunk(session, &format!("unknown instruction {other}")),
	};
}

fn chunk(session: &str, text: &str) -> Action {
	let update = Update::SessionMessageChunk(MessageChunk {
		session: SessionIdentifier::new(session),
		message: MessageIdentifier::new("reply"),
		role: MessageRole::Assistant,
		content: ContentBlock::Text(TextContent::new(text)),
	});

	return Action::Emit(json(&update));
}

fn permission_request() -> PermissionRequest {
	let option = |identifier: &str, name: &str, kind| {
		return PermissionOption {
			identifier: PermissionOptionIdentifier::new(identifier),
			name: name.to_owned(),
			kind,
			characters_left_out: None,
		};
	};

	return PermissionRequest {
		identifier: PermissionRequestIdentifier::new("request"),
		tool_call: None,
		title: "Run a command".to_owned(),
		detail: None,
		characters_left_out: None,
		content: Vec::new(),
		options: vec![
			option("allow", "Allow", PermissionOptionKind::AllowOnce),
			option("reject", "Reject", PermissionOptionKind::RejectOnce),
		],
		status: PermissionRequestStatus::Pending,
		selected_option: None,
		answered_by: None,
	};
}

fn question() -> Question {
	return Question {
		identifier: QuestionIdentifier::new("question"),
		title: "Which name?".to_owned(),
		detail: None,
		characters_left_out: None,
		input: QuestionInput::Text(TextInput { multiline: false, placeholder: None, initial_text: None }),
		status: QuestionStatus::Pending,
		answer: None,
		answered_by: None,
	};
}

fn end_turn(reason: Option<&StopReason>) -> Action {
	return Action::EndTurn(reason.map(json));
}

fn write(text: &str) -> Action {
	return Action::Write(format!("{text}\n").into_bytes());
}

fn variable(name: &str, value: &str) -> Variable {
	return Variable { name: name.to_owned(), value: value.to_owned() };
}

fn describe(value: &Value) -> String {
	return match value {
		Value::Text(text) => text.clone(),
		Value::Number(number) => number.to_string(),
		Value::Integer(integer) => integer.to_string(),
		Value::Boolean(boolean) => boolean.to_string(),
	};
}

fn json(value: &impl serde::Serialize) -> String {
	return serde_json::to_string(value).expect("a value of the session model encodes as JSON");
}

// The export macro expands to `unsafe` exported functions.
#[allow(unsafe_code)]
mod export {
	use super::Plugin;

	super::bindings::export!(Plugin with_types_in super::bindings);
}
