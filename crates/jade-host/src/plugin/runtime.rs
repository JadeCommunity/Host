use super::background::BackgroundPrograms;
use super::background::Ended;
use super::background::git;
use super::bindings::background::exports::jade::host::program_events;
use super::bindings::background::jade::host::background_programs;
use super::bindings::background::jade::host::background_programs::Refusal;
use super::bindings::changes::exports::jade::host::change_events;
use super::bindings::changes::jade::host::changes;
use super::bindings::changes::jade::host::changes::FileContent;
use super::bindings::exports::jade::host::agents;
use super::bindings::exports::jade::host::driver;
use super::bindings::jade::host::programs;
use super::bindings::jade::host::settings;
use super::bindings::jade::host::settings::Setting;
use super::bindings::runner::exports::jade::runner::script;
use super::bindings::runner::exports::jade::runner::script::Exports;
use super::bindings::runner::jade::runner::reports;
use super::bindings::runner::jade::runner::reports::Failure;
use super::bindings::runner::jade::runner::reports::Level;
use super::bindings::worktrees::exports::jade::host::worktree_events;
use super::bindings::worktrees::jade::host::worktrees;
use super::changes::PATCH_BYTES;
use super::error::CallError;
use super::error::LoadError;
use super::limits::MemoryLimiter;
use super::limits::PluginLimits;
use super::log::PluginLogger;
use super::log::shorten;
use super::manifest::Export;
use super::manifest::Interface;
use super::manifest::Manifest;
use super::programs::AgentProgram;
use super::programs::ProgramAccess;
use super::question::Answer;
use super::question::OpenQuestions;
use super::question::Question;
use super::runner::SharedRunner;
use super::source::PluginFiles;
use super::view::DeclaredViewKind;
use jade_protocol::ChangedContent;
use jade_protocol::FilePatch;
use jade_protocol::NoPatch;
use std::io;
use std::path::Path;
use tokio::sync::oneshot;
use tokio::time::error::Elapsed;
use tokio::time::timeout;
use wasmtime::Engine;
use wasmtime::Store;
use wasmtime::component::Component;
use wasmtime::component::HasSelf;
use wasmtime::component::InstancePre;
use wasmtime::component::Linker;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::WasiCtx;
use wasmtime_wasi::WasiCtxView;
use wasmtime_wasi::WasiView;

/// The interface of `wit/host.wit` that declares only types: the settings
/// that the exports take.
const TYPES_ONLY_INTERFACE: &str = "settings";

/// The interface that a plugin gets for a view of changes.
const CHANGES_INTERFACE: &str = "changes";

/// The interface that a plugin gets for what it knows about worktrees.
const WORKTREES_INTERFACE: &str = "worktrees";

/// The longest message of an error that a plugin throws, in bytes. A session
/// shows it as its error.
const MESSAGE_BYTES: usize = 2000;

/// What the host keeps for one running plugin instance.
pub(super) struct PluginState {
	programs: ProgramAccess,
	background: BackgroundPrograms,
	questions: OpenQuestions,
	limiter: MemoryLimiter,
	log: PluginLogger,

	/// What the runner reported about the call that runs.
	failure: Option<Failure>,

	wasi: WasiCtx,
	table: ResourceTable,
}

impl PluginState {
	pub(super) fn new(
		programs: ProgramAccess,
		background: BackgroundPrograms,
		log: PluginLogger,
		limits: &PluginLimits,
	) -> Self {
		return Self {
			programs,
			background,
			questions: OpenQuestions::default(),
			limiter: MemoryLimiter::new(limits.memory_bytes),
			log,
			failure: None,
			// An empty context: no files, environment, arguments, network or input, and the output is discarded.
			wasi: WasiCtx::builder().build(),
			table: ResourceTable::new(),
		};
	}
}

impl settings::Host for PluginState {}

impl background_programs::Host for PluginState {
	async fn start(
		&mut self,
		name: String,
		arguments: Vec<String>,
		folder: String,
		limits: background_programs::Limits,
	) -> Result<u32, Refusal> {
		if !self.background.is_declared() || !self.programs.is_reachable(&name) {
			return Err(Refusal::NotDeclared);
		}

		let arguments = git::checked_arguments(&name, arguments).ok_or(Refusal::ArgumentRefused)?;

		let command = self.programs.background_command(&name, arguments).ok_or(Refusal::NotFound)?;

		return self.background.start(command, folder, limits);
	}

	async fn read(&mut self, program: u32, offset: u32, length: u32) -> Option<Vec<u8>> {
		return self.background.read(program, offset, length);
	}

	async fn release(&mut self, program: u32) {
		self.background.release(program);
	}
}

impl changes::Host for PluginState {
	async fn answer_look(&mut self, look: u32, answer: String) {
		self.questions.answer(look, Answer::Look(answer));
	}

	async fn answer_file(&mut self, request: u32, content: FileContent) {
		let content = match content {
			FileContent::Patch(program) => match self.background.take(program) {
				Some(patch) if patch.len() > PATCH_BYTES => ChangedContent::TooLarge(NoPatch {}),
				Some(patch) => ChangedContent::Patch(FilePatch { patch: String::from_utf8_lossy(&patch).into_owned() }),
				None => {
					let problem = format!("the host keeps no output of the program {program}");
					self.questions.answer(request, Answer::Failed(problem));

					return;
				}
			},
			FileContent::Binary => ChangedContent::Binary(NoPatch {}),
			FileContent::TooLarge => ChangedContent::TooLarge(NoPatch {}),
			FileContent::Gone => ChangedContent::Gone(NoPatch {}),
		};

		self.questions.answer(request, Answer::File(content));
	}

	async fn fail(&mut self, number: u32, problem: String) {
		self.questions.answer(number, Answer::Failed(shorten(&problem, MESSAGE_BYTES)));
	}
}

impl worktrees::Host for PluginState {
	async fn answer_list(&mut self, number: u32, answer: String) {
		self.questions.answer(number, Answer::Repositories(answer));
	}

	async fn answer_check(&mut self, number: u32, answer: String) {
		self.questions.answer(number, Answer::Worktree(answer));
	}

	async fn fail(&mut self, number: u32, problem: String) {
		self.questions.answer(number, Answer::Failed(shorten(&problem, MESSAGE_BYTES)));
	}
}

impl reports::Host for PluginState {
	async fn fail(&mut self, failure: Failure) {
		self.failure = Some(failure);
	}

	async fn log(&mut self, level: Level, text: String) {
		self.log.line(level, &text);
	}
}

impl WasiView for PluginState {
	fn ctx(&mut self) -> WasiCtxView<'_> {
		return WasiCtxView { ctx: &mut self.wasi, table: &mut self.table };
	}
}

/// A `server.js`, and how to load it into an instance of the runner.
struct Script {
	source: String,
	loader: script::GuestIndices,
}

/// The code of a plugin, ready to make instances: a compiled component, linked
/// to the interfaces its manifest declares, or the runner with a `server.js`.
/// It has the exports that the host calls.
pub(super) struct Runtime {
	engine: Engine,
	instance: InstancePre<PluginState>,
	agents: agents::GuestIndices,
	driver: Option<driver::GuestIndices>,
	program_events: Option<program_events::GuestIndices>,
	change_events: Option<change_events::GuestIndices>,
	worktree_events: Option<worktree_events::GuestIndices>,
	script: Option<Script>,
}

impl Runtime {
	/// Loads the code that `manifest` names. Returns nothing when it names none.
	pub(super) fn load(
		engine: &Engine,
		runner: &SharedRunner,
		files: &PluginFiles,
		manifest: &Manifest,
	) -> Result<Option<Self>, LoadError> {
		if let Some(server) = &manifest.server {
			return Self::load_server(engine, runner, files, manifest, server).map(Some);
		}

		let Some(component) = &manifest.component else {
			return Ok(None);
		};

		return Self::load_component(engine, files, manifest, component).map(Some);
	}

	/// Creates an instance under `limits`, and loads the `server.js` of the plugin
	/// into it when it has one. Each of the two has the same limit by the clock as
	/// a call.
	pub(super) async fn start(&self, state: PluginState, limits: &PluginLimits) -> Result<Running, CallError> {
		let mut store = Store::new(&self.engine, state);

		store.limiter(|state| return &mut state.limiter);

		// A plugin that computes without waiting yields to the host every tick, so the limit by the clock can drop it.
		store.set_epoch_deadline(1);
		store.epoch_deadline_async_yield_and_update(1);

		let instantiated = timeout(limits.call_duration, self.instance.instantiate_async(&mut store)).await;

		let instance = match instantiated {
			Ok(Ok(instance)) => instance,
			Ok(Err(error)) => return Err(instantiate_error(&error, store.data(), limits)),
			Err(_) => return Err(CallError::TimeLimit { limit: limits.call_duration }),
		};

		let agents = self
			.agents
			.load(&mut store, &instance)
			.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

		let driver = self
			.driver
			.as_ref()
			.map(|indices| return indices.load(&mut store, &instance))
			.transpose()
			.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

		let program_events = self
			.program_events
			.as_ref()
			.map(|indices| return indices.load(&mut store, &instance))
			.transpose()
			.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

		let change_events = self
			.change_events
			.as_ref()
			.map(|indices| return indices.load(&mut store, &instance))
			.transpose()
			.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

		let worktree_events = self
			.worktree_events
			.as_ref()
			.map(|indices| return indices.load(&mut store, &instance))
			.transpose()
			.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

		if let Some(script) = &self.script {
			let guest = script
				.loader
				.load(&mut store, &instance)
				.map_err(|error| return instantiate_error(&error, store.data(), limits))?;

			// Which call makes the instance is up to the host, so what the code reaches while it loads does not depend on it.
			store.data_mut().programs.set_available(false);

			let exports: Exports = [
				(driver.is_some(), Exports::DRIVER),
				(program_events.is_some(), Exports::PROGRAM_EVENTS),
				(change_events.is_some(), Exports::CHANGE_EVENTS),
				(worktree_events.is_some(), Exports::WORKTREE_EVENTS),
			]
			.into_iter()
			.filter(|(is_there, _)| return *is_there)
			.fold(Exports::empty(), |exports, (_, export)| return exports | export);

			let call = guest.call_load(&mut store, &script.source, exports);
			let outcome = timeout(limits.call_duration, call).await;

			settle(outcome, store.data_mut(), limits)?.map_err(|failure| {
				let Failure { message, stack } = failure;

				return CallError::Load { message: shorten(&message, MESSAGE_BYTES), stack };
			})?;
		}

		return Ok(Running { store, agents, driver, program_events, change_events, worktree_events });
	}

	/// Reads the `server.js` at `relative`. No code of it runs yet, so an error
	/// in it shows with the first instance.
	fn load_server(
		engine: &Engine,
		runner: &SharedRunner,
		files: &PluginFiles,
		manifest: &Manifest,
		relative: &Path,
	) -> Result<Self, LoadError> {
		let source = files
			.read(relative)
			.and_then(|bytes| {
				return String::from_utf8(bytes.into_owned())
					.map_err(|error| return io::Error::new(io::ErrorKind::InvalidData, error));
			})
			.map_err(|source| return LoadError::ReadServer { path: files.describe(relative), source })?;

		let runner = runner.get(engine)?;

		return Ok(Self {
			engine: engine.clone(),
			instance: runner.instance,
			agents: runner.agents,
			driver: manifest.has_export(Export::Driver).then_some(runner.driver),
			program_events: manifest
				.interfaces
				.contains(&Interface::BackgroundPrograms)
				.then_some(runner.program_events),
			change_events: manifest.view(DeclaredViewKind::Changes).map(|_| return runner.change_events),
			worktree_events: manifest.has_export(Export::WorktreeEvents).then_some(runner.worktree_events),
			script: Some(Script { source, loader: runner.script }),
		});
	}

	/// Compiles the component at `relative`, checks what it imports and exports,
	/// and links it.
	fn load_component(
		engine: &Engine,
		files: &PluginFiles,
		manifest: &Manifest,
		relative: &Path,
	) -> Result<Self, LoadError> {
		let path = files.describe(relative);
		let bytes = files
			.read(relative)
			.map_err(|source| LoadError::ReadComponent { path: path.clone(), source })?;

		let component = Component::new(engine, bytes)
			.map_err(|error| LoadError::CompileComponent { path, detail: format!("{error:#}") })?;

		check_imports(engine, &component, manifest)?;

		let mut linker = Linker::new(engine);

		link_host(&mut linker)?;

		if manifest.interfaces.contains(&Interface::Programs) {
			link_programs(&mut linker)?;
		}

		let has_background_programs = manifest.interfaces.contains(&Interface::BackgroundPrograms);

		if has_background_programs {
			link_background_programs(&mut linker)?;
		}

		let changes_view = manifest.view(DeclaredViewKind::Changes);

		if changes_view.is_some() {
			link_changes(&mut linker)?;
		}

		if manifest.has_export(Export::WorktreeEvents) {
			link_worktrees(&mut linker)?;
		}

		let instance = linker.instantiate_pre(&component).map_err(|error| return link_error(&error))?;

		let agents = agents::GuestIndices::new(&instance).map_err(|error| return missing_export("agents", &error))?;

		let driver = manifest
			.has_export(Export::Driver)
			.then(|| return driver::GuestIndices::new(&instance))
			.transpose()
			.map_err(|error| return missing_export("driver", &error))?;

		let program_events = has_background_programs
			.then(|| return program_events::GuestIndices::new(&instance))
			.transpose()
			.map_err(|error| return missing_export("program-events", &error))?;

		let change_events = changes_view
			.map(|_| return change_events::GuestIndices::new(&instance))
			.transpose()
			.map_err(|error| return missing_export("change-events", &error))?;

		let worktree_events = manifest
			.has_export(Export::WorktreeEvents)
			.then(|| return worktree_events::GuestIndices::new(&instance))
			.transpose()
			.map_err(|error| return missing_export("worktree-events", &error))?;

		return Ok(Self {
			engine: engine.clone(),
			instance,
			agents,
			driver,
			program_events,
			change_events,
			worktree_events,
			script: None,
		});
	}
}

/// An instance of a plugin and its memory. It keeps its state between calls.
///
/// Each call runs under the limit by the clock of `limits`. When the limit
/// passes, the call is dropped, and wasmtime runs no more code of the plugin
/// for it. The instance is then in an unknown state, so the caller must
/// discard it, as it must after every error that
/// [discards it](CallError::discards_instance).
pub(super) struct Running {
	store: Store<PluginState>,
	agents: agents::Guest,
	driver: Option<driver::Guest>,
	program_events: Option<program_events::Guest>,
	change_events: Option<change_events::Guest>,
	worktree_events: Option<worktree_events::Guest>,
}

impl Running {
	/// The driver of the instance, when the manifest declares it.
	pub(super) fn driver(&self) -> Option<driver::Guest> {
		return self.driver.clone();
	}

	/// Whether the plugin waits for the end of `program`, which this instance started.
	pub(super) fn is_waiting_for(&self, program: u32) -> bool {
		return self.store.data().background.is_waiting_for(program);
	}

	/// Tells the plugin that a program is over. It reaches its programs as in
	/// [`detect`](Self::detect), so that it can start the next one.
	pub(super) async fn on_ended(
		&mut self,
		ended: Ended,
		agent_program: Option<AgentProgram>,
		limits: &PluginLimits,
	) -> Result<(), CallError> {
		// Only a plugin that declares the interface starts programs, and the runtime loads the events for it.
		let Some(events) = &self.program_events else {
			return Ok(());
		};

		let state = self.store.data_mut();
		state.programs.set_available(true);
		state.programs.set_agent(agent_program);
		let ended = state.background.end(ended);

		let call = events.call_on_ended(&mut self.store, &ended);
		let outcome = timeout(limits.call_duration, call).await;

		return settle(outcome, self.store.data_mut(), limits);
	}

	/// Asks the plugin `question`. It reaches its programs as in
	/// [`detect`](Self::detect). The answer comes through what this returns, now or
	/// after a later call.
	pub(super) async fn ask(
		&mut self,
		question: &Question,
		agent_program: Option<AgentProgram>,
		limits: &PluginLimits,
	) -> Result<oneshot::Receiver<Answer>, CallError> {
		let state = self.store.data_mut();
		let answer = state.questions.open(question.number());

		let is_answered = match question {
			Question::Look(_) | Question::File(_) => self.change_events.is_some(),
			Question::Repositories(_) | Question::Worktree(_) => self.worktree_events.is_some(),
		};

		// Without the interface nobody answers, and whoever waits hears that at once.
		if !is_answered {
			state.questions.close(question.number());

			return Ok(answer);
		}

		state.programs.set_available(true);
		state.programs.set_agent(agent_program);

		let call = async {
			return match (question, &self.change_events, &self.worktree_events) {
				(Question::Look(look), Some(events), _) => events.call_on_look(&mut self.store, look).await,
				(Question::File(request), Some(events), _) => events.call_on_file(&mut self.store, request).await,
				(Question::Repositories(request), _, Some(events)) => {
					events.call_on_list(&mut self.store, request).await
				}
				(Question::Worktree(request), _, Some(events)) => events.call_on_check(&mut self.store, request).await,
				_ => Ok(()),
			};
		};

		let outcome = timeout(limits.call_duration, call).await;
		settle(outcome, self.store.data_mut(), limits)?;

		return Ok(answer);
	}

	/// Ends the instance and the programs that it started. They got the signal when it
	/// returns. An instance that drops ends them too, a little later.
	pub(super) async fn shut_down(self) {
		self.store.into_data().background.shut_down().await;
	}

	/// Calls `agents.detect`. The plugin reaches its programs, and asking for
	/// the program of its agent runs `agent_program` (see
	/// [`ProgramAccess::set_agent`]).
	pub(super) async fn detect(
		&mut self,
		agent: &str,
		settings: &[Setting],
		agent_program: Option<AgentProgram>,
		limits: &PluginLimits,
	) -> Result<agents::Status, CallError> {
		let programs = &mut self.store.data_mut().programs;
		programs.set_available(true);
		programs.set_agent(agent_program);

		let call = self.agents.call_detect(&mut self.store, agent, settings);
		let outcome = timeout(limits.call_duration, call).await;

		return settle(outcome, self.store.data_mut(), limits);
	}

	/// Runs `call` on `driver`, the driver of this instance. A driver does no I/O
	/// (D-0080), so its calls reach no program.
	pub(super) async fn call_driver<Answer>(
		&mut self,
		driver: &driver::Guest,
		call: impl AsyncFnOnce(&driver::Guest, &mut Store<PluginState>) -> wasmtime::Result<Answer>,
		limits: &PluginLimits,
	) -> Result<Answer, CallError> {
		self.store.data_mut().programs.set_available(false);

		let outcome = timeout(limits.call_duration, call(driver, &mut self.store)).await;

		return settle(outcome, self.store.data_mut(), limits);
	}
}

/// Turns the outcome of a call under a time limit into its result. When the
/// runner reported that the code of the plugin threw, what the call returned
/// has no meaning.
fn settle<T>(
	outcome: Result<wasmtime::Result<T>, Elapsed>,
	state: &mut PluginState,
	limits: &PluginLimits,
) -> Result<T, CallError> {
	if let Some(Failure { message, stack }) = state.failure.take()
		&& matches!(outcome, Ok(Ok(_)))
	{
		return Err(CallError::Thrown { message: shorten(&message, MESSAGE_BYTES), stack });
	}

	return match outcome {
		Ok(Ok(value)) => Ok(value),
		Ok(Err(error)) => Err(classify(&error, state, limits)),
		Err(_) => Err(CallError::TimeLimit { limit: limits.call_duration }),
	};
}

fn instantiate_error(error: &wasmtime::Error, state: &PluginState, limits: &PluginLimits) -> CallError {
	return match classify(error, state, limits) {
		CallError::Trapped { detail } => CallError::Instantiate { detail },
		other => other,
	};
}

fn classify(error: &wasmtime::Error, state: &PluginState, limits: &PluginLimits) -> CallError {
	if state.limiter.exceeded() {
		return CallError::MemoryLimit { limit: limits.memory_bytes };
	}

	return CallError::Trapped { detail: format!("{error:#}") };
}

/// Refuses a component that imports a host interface its manifest does not
/// declare, or anything else the host does not provide. WASI interfaces come
/// with an empty context, and `settings` holds only types, so they are always
/// allowed.
fn check_imports(engine: &Engine, component: &Component, manifest: &Manifest) -> Result<(), LoadError> {
	for (name, _) in component.component_type().imports(engine) {
		if name.starts_with("wasi:") {
			continue;
		}

		let interface = name
			.strip_prefix("jade:host/")
			.map(|rest| return rest.split('@').next().unwrap_or(rest))
			.ok_or_else(|| return LoadError::UnknownImport { import: name.to_owned() })?;

		let is_of_view = interface == CHANGES_INTERFACE && manifest.view(DeclaredViewKind::Changes).is_some();
		let is_of_worktrees = interface == WORKTREES_INTERFACE && manifest.has_export(Export::WorktreeEvents);

		if interface == TYPES_ONLY_INTERFACE || is_of_view || is_of_worktrees {
			continue;
		}

		match Interface::from_name(interface) {
			Some(declared) if manifest.interfaces.contains(&declared) => {}
			Some(_) => return Err(LoadError::UndeclaredInterface { interface: interface.to_owned() }),
			None => return Err(LoadError::UnknownImport { import: name.to_owned() }),
		}
	}

	return Ok(());
}

/// Links what every plugin may import: WASI, whose context is empty, and the
/// types of the settings.
pub(super) fn link_host(linker: &mut Linker<PluginState>) -> Result<(), LoadError> {
	wasmtime_wasi::p2::add_to_linker_async(linker).map_err(|error| return link_error(&error))?;

	return settings::add_to_linker::<PluginState, HasSelf<PluginState>>(linker, |state| return state)
		.map_err(|error| return link_error(&error));
}

/// Links the programs. What a plugin reaches through them is up to its
/// [`ProgramAccess`].
pub(super) fn link_programs(linker: &mut Linker<PluginState>) -> Result<(), LoadError> {
	return programs::add_to_linker::<PluginState, HasSelf<ProgramAccess>>(linker, |state| return &mut state.programs)
		.map_err(|error| return link_error(&error));
}

/// Links the programs that run beside a plugin. Whether a plugin reaches any is up to
/// its [`BackgroundPrograms`].
pub(super) fn link_background_programs(linker: &mut Linker<PluginState>) -> Result<(), LoadError> {
	return background_programs::add_to_linker::<PluginState, HasSelf<PluginState>>(linker, |state| return state)
		.map_err(|error| return link_error(&error));
}

/// Links the answers about the changes of a session. Without a question they do nothing.
pub(super) fn link_changes(linker: &mut Linker<PluginState>) -> Result<(), LoadError> {
	return changes::add_to_linker::<PluginState, HasSelf<PluginState>>(linker, |state| return state)
		.map_err(|error| return link_error(&error));
}

/// Links the answers about worktrees. Without a question they do nothing.
pub(super) fn link_worktrees(linker: &mut Linker<PluginState>) -> Result<(), LoadError> {
	return worktrees::add_to_linker::<PluginState, HasSelf<PluginState>>(linker, |state| return state)
		.map_err(|error| return link_error(&error));
}

pub(super) fn link_error(error: &wasmtime::Error) -> LoadError {
	return LoadError::Link { detail: format!("{error:#}") };
}

fn missing_export(interface: &str, error: &wasmtime::Error) -> LoadError {
	return LoadError::MissingExport { interface: interface.to_owned(), detail: format!("{error:#}") };
}
