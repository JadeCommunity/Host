//! The exports of the component: `script`, which loads the code of a plugin,
//! and the interfaces of a plugin, passed on to that code.

use crate::engine::Engine;
use crate::engine::Function;
use crate::engine::Interface;
use crate::failure;
use crate::values::FromPlugin;
use bindings::exports::jade::host::agents;
use bindings::exports::jade::host::change_events;
use bindings::exports::jade::host::driver;
use bindings::exports::jade::host::program_events;
use bindings::exports::jade::host::worktree_events;
use bindings::exports::jade::runner::script;
use bindings::exports::jade::runner::script::Exports;
use bindings::jade::host::settings::Setting;
use bindings::jade::runner::reports;
use bindings::jade::runner::reports::Failure;
use rquickjs::function::IntoArgs;
use std::cell::RefCell;

/// Bindings generated from `wit/host.wit` and `wit/runner.wit`, for the
/// `runner` world.
// wit-bindgen generates `unsafe` glue that the component model needs, and a
// `Vec::from_raw_parts` call that clippy flags. Both stay inside this module.
#[allow(unsafe_code, clippy::same_length_and_capacity)]
pub mod bindings {
	wit_bindgen::generate!({
		path: ["../../wit", "wit"],
		world: "jade:runner/runner",
		generate_all,
		pub_export_macro: true,
	});
}

const DETECT: Function = Function { interface: Interface::Agents, name: "detect" };
const START: Function = Function { interface: Interface::Driver, name: "start" };
const ON_OUTPUT: Function = Function { interface: Interface::Driver, name: "onOutput" };
const ON_COMMAND: Function = Function { interface: Interface::Driver, name: "onCommand" };
const ON_EXIT: Function = Function { interface: Interface::Driver, name: "onExit" };
const LIST_MODELS: Function = Function { interface: Interface::Driver, name: "listModels" };
const ON_LISTING_OUTPUT: Function = Function { interface: Interface::Driver, name: "onListingOutput" };
const ON_ENDED: Function = Function { interface: Interface::ProgramEvents, name: "onEnded" };
const ON_LOOK: Function = Function { interface: Interface::ChangeEvents, name: "onLook" };
const ON_FILE: Function = Function { interface: Interface::ChangeEvents, name: "onFile" };
const ON_LIST: Function = Function { interface: Interface::WorktreeEvents, name: "onList" };
const ON_CHECK: Function = Function { interface: Interface::WorktreeEvents, name: "onCheck" };

thread_local! {
	/// The plugin that this instance runs.
	static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

struct Runner;

impl script::Guest for Runner {
	fn load(source: String, exports: Exports) -> Result<(), Failure> {
		let mut functions = vec![DETECT];

		if exports.contains(Exports::DRIVER) {
			functions.extend([START, ON_OUTPUT, ON_COMMAND, ON_EXIT, LIST_MODELS, ON_LISTING_OUTPUT]);
		}

		if exports.contains(Exports::PROGRAM_EVENTS) {
			functions.push(ON_ENDED);
		}

		if exports.contains(Exports::CHANGE_EVENTS) {
			functions.extend([ON_LOOK, ON_FILE]);
		}

		if exports.contains(Exports::WORKTREE_EVENTS) {
			functions.extend([ON_LIST, ON_CHECK]);
		}

		let engine = Engine::load(&source, &functions)?;

		ENGINE.set(Some(engine));

		return Ok(());
	}
}

impl agents::Guest for Runner {
	fn detect(agent: String, settings: Vec<Setting>) -> agents::Status {
		return answer(DETECT, (agent, settings), || {
			return agents::Status {
				version: None,
				sign_in: agents::SignIn::Unknown,
				support: agents::Support::Supported,
			};
		});
	}
}

impl driver::Guest for Runner {
	fn start(session: driver::SessionStart) -> driver::Launch {
		return answer(START, (session,), || {
			return driver::Launch { arguments: Vec::new(), environment: Vec::new(), actions: Vec::new() };
		});
	}

	fn on_output(session: String, line: String) -> Vec<driver::Action> {
		return answer(ON_OUTPUT, (session, line), Vec::new);
	}

	fn on_command(session: String, command: driver::Command) -> Vec<driver::Action> {
		return answer(ON_COMMAND, (session, command), Vec::new);
	}

	fn on_exit(session: String, code: Option<i32>) -> Vec<driver::Action> {
		return answer(ON_EXIT, (session, code), Vec::new);
	}

	fn list_models(agent: String, settings: Vec<Setting>) -> driver::Listing {
		return answer(LIST_MODELS, (agent, settings), || {
			return driver::Listing { arguments: Vec::new(), environment: Vec::new(), input: Vec::new() };
		});
	}

	fn on_listing_output(agent: String, line: String) -> Option<driver::ListingAnswer> {
		return answer(ON_LISTING_OUTPUT, (agent, line), || return None);
	}
}

impl program_events::Guest for Runner {
	fn on_ended(ended: program_events::EndedProgram) {
		answer(ON_ENDED, (ended,), || return);
	}
}

impl change_events::Guest for Runner {
	fn on_look(look: change_events::Look) {
		answer(ON_LOOK, (look,), || return);
	}

	fn on_file(request: change_events::FileRequest) {
		answer(ON_FILE, (request,), || return);
	}
}

impl worktree_events::Guest for Runner {
	fn on_list(request: worktree_events::ListRequest) {
		answer(ON_LIST, (request,), || return);
	}

	fn on_check(request: worktree_events::CheckRequest) {
		answer(ON_CHECK, (request,), || return);
	}
}

/// Calls `function` of the plugin with `arguments`. When it fails, tells the
/// host, and returns `placeholder`, which the host drops.
fn answer<Arguments, Answer>(function: Function, arguments: Arguments, placeholder: impl FnOnce() -> Answer) -> Answer
where
	Arguments: for<'js> IntoArgs<'js>,
	Answer: FromPlugin,
{
	let outcome = ENGINE.with_borrow(|engine| {
		return engine
			.as_ref()
			.ok_or_else(|| return failure::of_message("the runner has no plugin".to_owned()))?
			.call(function, arguments);
	});

	return outcome.unwrap_or_else(|failure| {
		reports::fail(&failure);

		return placeholder();
	});
}

// The export macro expands to `unsafe` exported functions.
#[allow(unsafe_code)]
mod export {
	use super::Runner;

	super::bindings::export!(Runner with_types_in super::bindings);
}
