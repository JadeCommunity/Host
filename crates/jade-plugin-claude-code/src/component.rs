//! The exports of the component: the glue between the interfaces of
//! `wit/host.wit` and the code that does the work.

use crate::action::Action;
use crate::command::Command;
use crate::detection::SignIn;
use crate::detection::detect;
use crate::detection::sign_in;
use crate::listing;
use crate::listing::Reading;
use crate::session::Session;
use bindings::exports::jade::host::agents;
use bindings::exports::jade::host::driver;
use bindings::jade::host::programs;
use bindings::jade::host::settings::Setting;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::ModelChoice;
use jade_protocol::Plan;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswer;
use serde::Serialize;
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

/// How long `claude --version` and `claude auth status` may take, in milliseconds.
const DETECTION_TIMEOUT_MILLISECONDS: u32 = 10_000;

/// How much `claude --version` and `claude auth status` may print, in bytes.
const DETECTION_OUTPUT_BYTES: u32 = 4096;

thread_local! {
	/// The sessions that run. The instance keeps them between calls.
	static SESSIONS: RefCell<BTreeMap<String, Session>> = const { RefCell::new(BTreeMap::new()) };

	/// What the listing of the models has read so far. A new listing starts it again.
	static LISTING: RefCell<Reading> = RefCell::new(Reading::default());
}

struct Plugin;

impl agents::Guest for Plugin {
	fn detect(_agent: String, _settings: Vec<Setting>) -> agents::Status {
		let output = programs::run("claude", &["--version".to_owned()], detection_limits())
			.ok()
			.filter(|output| return output.exit_code == 0);

		let detection = detect(output.as_ref().map(|output| return output.standard_output.as_str()));

		let support = detection
			.update_hint
			.map_or(agents::Support::Supported, agents::Support::Unsupported);

		// A program that did not run says nothing about the sign-in.
		let sign_in = output.map_or(agents::SignIn::Unknown, |_| return read_sign_in());

		return agents::Status { version: detection.version, sign_in, support };
	}
}

const fn detection_limits() -> programs::Limits {
	return programs::Limits {
		timeout_milliseconds: DETECTION_TIMEOUT_MILLISECONDS,
		output_bytes: DETECTION_OUTPUT_BYTES,
	};
}

/// Asks `claude auth status` whether Claude Code is signed in.
fn read_sign_in() -> agents::SignIn {
	let status = programs::run("claude", &["auth".to_owned(), "status".to_owned()], detection_limits()).ok();

	return match sign_in(status.map(|status| return status.exit_code)) {
		SignIn::Unknown => agents::SignIn::Unknown,
		SignIn::SignedIn => agents::SignIn::SignedIn,
		SignIn::Required(hint) => agents::SignIn::Required(hint),
	};
}

impl driver::Guest for Plugin {
	fn start(session: driver::SessionStart) -> driver::Launch {
		// A plan that does not decode is the host's mistake, and the session
		// starts without one rather than not at all.
		let plan = serde_json::from_str::<Plan>(&session.plan).unwrap_or_default();

		let model = session
			.model
			.map(|choice| return ModelChoice { model: choice.model, effort: choice.effort });

		let mut state = Session::new(&session.session);
		let launch =
			state.start(session.agent_session.as_deref(), plan.entries, model.as_ref(), session.mode.as_deref());

		SESSIONS.with_borrow_mut(|sessions| return sessions.insert(session.session, state));

		return driver::Launch {
			arguments: launch.arguments,
			environment: launch
				.environment
				.into_iter()
				.map(|(name, value)| return driver::Variable { name, value })
				.collect(),
			actions: launch.actions.into_iter().map(into_action).collect(),
		};
	}

	fn on_output(session: String, line: String) -> Vec<driver::Action> {
		return with_session(&session, |state| return state.on_output(&line));
	}

	fn on_command(session: String, command: driver::Command) -> Vec<driver::Action> {
		let Some(command) = from_command(command) else {
			return Vec::new();
		};

		return with_session(&session, |state| return state.on_command(command));
	}

	fn on_exit(session: String, _code: Option<i32>) -> Vec<driver::Action> {
		let state = SESSIONS.with_borrow_mut(|sessions| return sessions.remove(&session));

		return state.map_or_else(Vec::new, |mut state| return state.on_exit().into_iter().map(into_action).collect());
	}

	fn list_models(_agent: String, _settings: Vec<Setting>) -> driver::Listing {
		LISTING.replace(Reading::default());

		let listing = listing::listing();
		let input: String = listing.input.iter().map(|frame| return format!("{frame}\n")).collect();

		return driver::Listing { arguments: listing.arguments, environment: Vec::new(), input: input.into_bytes() };
	}

	fn on_listing_output(_agent: String, line: String) -> Option<String> {
		let offer = LISTING.with_borrow_mut(|reading| return reading.read(&line));

		return offer.map(|offer| return json(&offer));
	}
}

/// Runs `call` on the session, and gives no action for a session that did not start.
fn with_session(session: &str, call: impl FnOnce(&mut Session) -> Vec<Action>) -> Vec<driver::Action> {
	let actions = SESSIONS.with_borrow_mut(|sessions| return sessions.get_mut(session).map(call));

	return actions.unwrap_or_default().into_iter().map(into_action).collect();
}

fn into_action(action: Action) -> driver::Action {
	return match action {
		Action::Emit(update) => driver::Action::Emit(json(&update)),
		Action::Write(frame) => {
			let mut line = frame.to_string();
			line.push('\n');

			driver::Action::Write(line.into_bytes())
		}
		Action::AskPermission(request) => driver::Action::AskPermission(json(&request)),
		Action::AskQuestion(question) => driver::Action::AskQuestion(json(&question)),
		Action::EndTurn(reason) => driver::Action::EndTurn(reason.as_ref().map(json)),
		Action::SignInRequired(hint) => driver::Action::SignInRequired(hint),
		Action::Stop => driver::Action::Stop,
	};
}

/// Decodes a command. Nothing stands for JSON that does not decode.
fn from_command(command: driver::Command) -> Option<Command> {
	return match command {
		driver::Command::Prompt(prompt) => {
			serde_json::from_str::<Vec<PromptContent>>(&prompt).ok().map(Command::Prompt)
		}
		driver::Command::Cancel => Some(Command::Cancel),
		driver::Command::AnswerPermission(answer) => {
			Some(Command::AnswerPermission { request: answer.request, option: answer.option })
		}
		driver::Command::AnswerQuestion(answer) => {
			let decoded: QuestionAnswer = serde_json::from_str(&answer.answer).ok()?;

			Some(Command::AnswerQuestion { question: answer.question, answer: decoded })
		}
		driver::Command::ChangeConfiguration(change) => {
			let value: ConfigurationOptionValue = serde_json::from_str(&change.value).ok()?;

			Some(Command::ChangeConfiguration { option: change.option, value })
		}
	};
}

fn json(value: &impl Serialize) -> String {
	return serde_json::to_string(value).expect("a value of the session model encodes as JSON");
}

// The export macro expands to `unsafe` exported functions.
#[allow(unsafe_code)]
mod export {
	use super::Plugin;

	super::bindings::export!(Plugin with_types_in super::bindings);
}
