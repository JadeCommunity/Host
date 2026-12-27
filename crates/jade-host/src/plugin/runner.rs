use super::bindings::background::exports::jade::host::program_events;
use super::bindings::changes::exports::jade::host::change_events;
use super::bindings::exports::jade::host::agents;
use super::bindings::exports::jade::host::driver;
use super::bindings::runner::exports::jade::runner::script;
use super::bindings::runner::jade::runner::reports;
use super::bindings::worktrees::exports::jade::host::worktree_events;
use super::error::LoadError;
use super::runtime::PluginState;
use super::runtime::link_background_programs;
use super::runtime::link_changes;
use super::runtime::link_error;
use super::runtime::link_host;
use super::runtime::link_programs;
use super::runtime::link_worktrees;
use std::sync::OnceLock;
use wasmtime::Engine;
use wasmtime::component::Component;
use wasmtime::component::HasSelf;
use wasmtime::component::InstancePre;
use wasmtime::component::Linker;

/// The compiled runner of the plugins in JavaScript, linked to everything that
/// it imports, with the exports that the host calls. Every such plugin has
/// instances of its own of it.
#[derive(Clone)]
pub(super) struct Runner {
	pub(super) instance: InstancePre<PluginState>,
	pub(super) agents: agents::GuestIndices,
	pub(super) driver: driver::GuestIndices,
	pub(super) program_events: program_events::GuestIndices,
	pub(super) change_events: change_events::GuestIndices,
	pub(super) worktree_events: worktree_events::GuestIndices,
	pub(super) script: script::GuestIndices,
}

impl Runner {
	fn compile(engine: &Engine, bytes: &[u8]) -> Result<Self, LoadError> {
		let component = Component::new(engine, bytes).map_err(|error| return link_error(&error))?;
		let mut linker = Linker::new(engine);

		link_host(&mut linker)?;
		link_programs(&mut linker)?;
		link_background_programs(&mut linker)?;
		link_changes(&mut linker)?;
		link_worktrees(&mut linker)?;
		reports::add_to_linker::<PluginState, HasSelf<PluginState>>(&mut linker, |state| return state)
			.map_err(|error| return link_error(&error))?;

		let instance = linker.instantiate_pre(&component).map_err(|error| return link_error(&error))?;

		return Ok(Self {
			agents: agents::GuestIndices::new(&instance).map_err(|error| return link_error(&error))?,
			driver: driver::GuestIndices::new(&instance).map_err(|error| return link_error(&error))?,
			program_events: program_events::GuestIndices::new(&instance).map_err(|error| return link_error(&error))?,
			change_events: change_events::GuestIndices::new(&instance).map_err(|error| return link_error(&error))?,
			worktree_events: worktree_events::GuestIndices::new(&instance)
				.map_err(|error| return link_error(&error))?,
			script: script::GuestIndices::new(&instance).map_err(|error| return link_error(&error))?,
			instance,
		});
	}
}

/// The runner of one host, which the first plugin that needs it compiles. A
/// host whose plugins are all components does not pay for it.
pub(super) struct SharedRunner<'a> {
	component: Option<&'a [u8]>,
	compiled: OnceLock<Result<Runner, String>>,
}

impl<'a> SharedRunner<'a> {
	pub(super) const fn new(component: Option<&'a [u8]>) -> Self {
		return Self { component, compiled: OnceLock::new() };
	}

	/// The runner, compiled for `engine`, which is the same in each call.
	pub(super) fn get(&self, engine: &Engine) -> Result<Runner, LoadError> {
		let component = self.component.ok_or(LoadError::NoRunner)?;

		return self
			.compiled
			.get_or_init(|| return Runner::compile(engine, component).map_err(|error| return error.to_string()))
			.clone()
			.map_err(|detail| return LoadError::Runner { detail });
	}
}
