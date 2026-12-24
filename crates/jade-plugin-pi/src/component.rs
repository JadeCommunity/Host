//! The component: the layer that exposes the detection and the driver to the
//! host through `wit/host.wit`. It converts values and holds the driver
//! between calls, and decides nothing.

use crate::detection;
use crate::detection::Support;
use crate::driver::Action;
use crate::driver::Command;
use crate::driver::Driver;
use crate::driver::Reading;
use crate::driver::SessionStart;
use bindings::exports::jade::host::agents;
use bindings::exports::jade::host::driver;
use bindings::jade::host::programs;
use bindings::jade::host::settings::Setting;
use jade_protocol::AgentOffer;
use jade_protocol::ModelChoice;
use serde::Serialize;
use std::cell::RefCell;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// The name of Pi's program, as the manifest declares it.
const PROGRAM: &str = "pi";

/// How long `pi --version` may run.
const VERSION_TIMEOUT_MILLISECONDS: u32 = 10_000;

/// How much `pi --version` may write.
const VERSION_OUTPUT_BYTES: u32 = 4096;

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
	/// What the driver learned about each session. The instance keeps it between calls.
	static DRIVER: RefCell<Driver> = RefCell::new(Driver::default());

	/// What the listing of the models has read so far. A new listing starts it again.
	static LISTING: RefCell<Reading> = RefCell::new(Reading::default());
}

struct Plugin;

impl agents::Guest for Plugin {
	fn detect(_agent: String, _settings: Vec<Setting>) -> agents::Status {
		let limits =
			programs::Limits { timeout_milliseconds: VERSION_TIMEOUT_MILLISECONDS, output_bytes: VERSION_OUTPUT_BYTES };

		let output = programs::run(PROGRAM, &["--version".to_owned()], limits)
			.ok()
			.filter(|output| return output.exit_code == 0);

		let Some(output) = output else {
			return agents::Status {
				version: None,
				sign_in: agents::SignIn::Unknown,
				support: agents::Support::Supported,
			};
		};

		let detection = detection::detect(&output.standard_output);

		let support = match detection.support {
			Support::Supported => agents::Support::Supported,
			Support::Unsupported(hint) => agents::Support::Unsupported(hint),
		};

		// Pi has no command that says whether a provider is set up, so a session
		// that Pi rejects for that reason says it (see `Action::SignInRequired`).
		return agents::Status { version: detection.version, sign_in: agents::SignIn::Unknown, support };
	}
}

impl driver::Guest for Plugin {
	fn start(session: driver::SessionStart) -> driver::Launch {
		let run = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.ok()
			.and_then(|elapsed| return u64::try_from(elapsed.as_millis()).ok())
			.unwrap_or_default();

		let model = session
			.model
			.map(|choice| return ModelChoice { model: choice.model, effort: choice.effort });

		let start = SessionStart {
			session: &session.session,
			agent_session: session.agent_session.as_deref(),
			run,
			model: model.as_ref(),
		};

		let launch = DRIVER.with_borrow_mut(|driver| return driver.start(&start));

		return driver::Launch {
			arguments: launch.arguments,
			environment: Vec::new(),
			actions: launch.actions.into_iter().map(convert).collect(),
		};
	}

	fn on_output(session: String, line: String) -> Vec<driver::Action> {
		let actions = DRIVER.with_borrow_mut(|driver| return driver.on_output(&session, &line));

		return actions.into_iter().map(convert).collect();
	}

	fn on_command(session: String, command: driver::Command) -> Vec<driver::Action> {
		let command = match command {
			driver::Command::Prompt(content) => Command::Prompt(content),
			driver::Command::Cancel => Command::Cancel,
			driver::Command::AnswerPermission(_) => Command::AnswerPermission,
			driver::Command::AnswerQuestion(answer) => {
				Command::AnswerQuestion { question: answer.question, answer: answer.answer }
			}
			driver::Command::ChangeConfiguration(change) => {
				Command::ChangeConfiguration { option: change.option, value: change.value }
			}
		};

		let actions = DRIVER.with_borrow_mut(|driver| return driver.on_command(&session, command));

		return actions.into_iter().map(convert).collect();
	}

	fn on_exit(session: String, _code: Option<i32>) -> Vec<driver::Action> {
		let actions = DRIVER.with_borrow_mut(|driver| return driver.on_exit(&session));

		return actions.into_iter().map(convert).collect();
	}

	fn list_models(_agent: String, _settings: Vec<Setting>) -> driver::Listing {
		LISTING.replace(Reading::default());

		let listing = crate::driver::listing();
		let input: String = listing.input.iter().map(|command| return format!("{command}\n")).collect();

		return driver::Listing { arguments: listing.arguments, environment: Vec::new(), input: input.into_bytes() };
	}

	fn on_listing_output(_agent: String, line: String) -> Option<String> {
		let models = LISTING.with_borrow_mut(|reading| return reading.read(&line));

		// Pi has no permission modes.
		return models.map(|models| return json(&AgentOffer { models, ..AgentOffer::default() }));
	}
}

fn convert(action: Action) -> driver::Action {
	return match action {
		Action::Emit(update) => driver::Action::Emit(json(&update)),
		Action::Write(bytes) => driver::Action::Write(bytes),
		Action::AskQuestion(question) => driver::Action::AskQuestion(json(&question)),
		Action::EndTurn(reason) => driver::Action::EndTurn(reason.as_ref().map(json)),
		Action::SignInRequired(hint) => driver::Action::SignInRequired(hint),
		Action::Stop => driver::Action::Stop,
	};
}

/// The JSON of a value of the session model. These types always encode, and
/// a failure would show as JSON that the host does not decode, which it
/// reports as an error of the plugin.
fn json(value: &impl Serialize) -> String {
	return serde_json::to_string(value).unwrap_or_default();
}

// The export macro expands to `unsafe` exported functions.
#[allow(unsafe_code)]
mod export {
	use super::Plugin;

	super::bindings::export!(Plugin with_types_in super::bindings);
}
