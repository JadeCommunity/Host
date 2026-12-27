//! A host for the runner, without the rest of Jade: it instantiates the
//! component that `host:runner` built, and keeps what the runner reports.

use bindings::Runner;
use bindings::exports::jade::host::agents::Status;
use bindings::exports::jade::host::change_events::FileRequest;
use bindings::exports::jade::host::change_events::Look;
use bindings::exports::jade::host::driver::Action;
use bindings::exports::jade::host::driver::Command;
use bindings::exports::jade::host::driver::Launch;
use bindings::exports::jade::host::driver::Listing;
use bindings::exports::jade::host::driver::ListingAnswer;
use bindings::exports::jade::host::driver::SessionStart;
use bindings::exports::jade::host::program_events::EndedProgram;
use bindings::exports::jade::host::worktree_events::CheckRequest;
use bindings::exports::jade::host::worktree_events::ListRequest;
use bindings::exports::jade::runner::script::Exports;
use bindings::jade::host::background_programs;
use bindings::jade::host::background_programs::Refusal;
use bindings::jade::host::changes;
use bindings::jade::host::changes::FileContent;
use bindings::jade::host::programs;
use bindings::jade::host::settings;
use bindings::jade::host::settings::Setting;
use bindings::jade::host::worktrees;
use bindings::jade::runner::reports;
use bindings::jade::runner::reports::Failure;
use bindings::jade::runner::reports::Level;
use std::path::Path;
use std::time::Duration;
use wasmtime::Config;
use wasmtime::Engine;
use wasmtime::OptLevel;
use wasmtime::Store;
use wasmtime::component::Component;
use wasmtime::component::HasSelf;
use wasmtime::component::Linker;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::WasiCtx;
use wasmtime_wasi::WasiCtxView;
use wasmtime_wasi::WasiView;

/// Bindings generated from the interfaces of the host and of the runner.
pub mod bindings {
	wasmtime::component::bindgen!({
		path: ["../../wit", "wit"],
		world: "jade:runner/runner",
		imports: { default: async },
		exports: { default: async },
	});
}

/// How much stack the code of the runner may use, and its fiber with the host's
/// functions on top. The README says why the runner needs it.
const STACK_BYTES: usize = 8 * 1024 * 1024;
const FIBER_BYTES: usize = STACK_BYTES + 2 * 1024 * 1024;

/// How long a call may take before its test fails.
const CALL_LIMIT: Duration = Duration::from_secs(20);

/// What the runner reached in the host.
#[derive(Default)]
pub struct Host {
	/// The failure of the call that runs.
	failure: Option<Failure>,

	/// The lines that the plugin logged, with their levels.
	pub log: Vec<(Level, String)>,

	/// The programs that the plugin ran, with their arguments.
	pub runs: Vec<(String, Vec<String>)>,

	/// The programs that the plugin started beside itself, with their arguments and
	/// their folder.
	pub started: Vec<(String, Vec<String>, String)>,

	/// The programs that the plugin released.
	pub released: Vec<u32>,

	/// What the plugin answered about changes and about worktrees, each with the number of the question.
	pub answers: Vec<(u32, String)>,

	wasi: WasiCtx,
	table: ResourceTable,
}

impl WasiView for Host {
	fn ctx(&mut self) -> WasiCtxView<'_> {
		return WasiCtxView { ctx: &mut self.wasi, table: &mut self.table };
	}
}

impl settings::Host for Host {}

impl reports::Host for Host {
	async fn fail(&mut self, failure: Failure) {
		self.failure = Some(failure);
	}

	async fn log(&mut self, level: Level, text: String) {
		self.log.push((level, text));
	}
}

/// Programs that do what their name says.
impl programs::Host for Host {
	async fn find(&mut self, name: String) -> Option<String> {
		return (name == "present").then(|| return "/programs/present".to_owned());
	}

	async fn run(
		&mut self,
		name: String,
		arguments: Vec<String>,
		limits: programs::Limits,
	) -> Result<programs::Output, programs::Failure> {
		self.runs.push((name.clone(), arguments));

		return match name.as_str() {
			"present" => Ok(programs::Output {
				exit_code: 3,
				standard_output: format!("{} ms, {} bytes", limits.timeout_milliseconds, limits.output_bytes),
				standard_error: "warning".to_owned(),
			}),
			"slow" => Err(programs::Failure::TimedOut),
			"loud" => Err(programs::Failure::OutputTooLarge),
			"absent" => Err(programs::Failure::NotFound),
			_ => Err(programs::Failure::NotDeclared),
		};
	}
}

/// Programs that the host takes or refuses as their name says. The output of each one
/// is the bytes from 0 to 9.
impl background_programs::Host for Host {
	async fn start(
		&mut self,
		name: String,
		arguments: Vec<String>,
		folder: String,
		_limits: background_programs::Limits,
	) -> Result<u32, Refusal> {
		let refusal = match name.as_str() {
			"present" => None,
			"absent" => Some(Refusal::NotFound),
			"careful" => Some(Refusal::ArgumentRefused),
			"many" => Some(Refusal::TooManyPrograms),
			_ => Some(Refusal::NotDeclared),
		};

		if let Some(refusal) = refusal {
			return Err(refusal);
		}

		self.started.push((name, arguments, folder));

		return Ok(7);
	}

	async fn read(&mut self, program: u32, offset: u32, length: u32) -> Option<Vec<u8>> {
		return (program == 7).then(|| return (0..10).skip(offset as usize).take(length as usize).collect());
	}

	async fn release(&mut self, program: u32) {
		self.released.push(program);
	}
}

impl changes::Host for Host {
	async fn answer_look(&mut self, look: u32, answer: String) {
		self.answers.push((look, answer));
	}

	async fn answer_file(&mut self, request: u32, content: FileContent) {
		self.answers.push((request, format!("{content:?}")));
	}

	async fn fail(&mut self, number: u32, problem: String) {
		self.answers.push((number, problem));
	}
}

impl worktrees::Host for Host {
	async fn answer_list(&mut self, number: u32, answer: String) {
		self.answers.push((number, format!("list {answer}")));
	}

	async fn answer_check(&mut self, number: u32, answer: String) {
		self.answers.push((number, format!("check {answer}")));
	}

	async fn fail(&mut self, number: u32, problem: String) {
		self.answers.push((number, problem));
	}
}

/// An instance of the runner with a plugin in it.
pub struct Plugin {
	store: Store<Host>,
	runner: Runner,
}

impl Plugin {
	/// Loads `source`, which has no driver.
	pub async fn load(source: &str) -> Result<Self, Failure> {
		return Self::start(source, Exports::empty()).await;
	}

	/// Loads `source`, which starts programs beside itself and hears of their end.
	pub async fn load_with_events(source: &str) -> Result<Self, Failure> {
		return Self::start(source, Exports::PROGRAM_EVENTS).await;
	}

	/// Loads `source`, which has a view of changes.
	pub async fn load_with_changes(source: &str) -> Result<Self, Failure> {
		return Self::start(source, Exports::CHANGE_EVENTS).await;
	}

	/// Loads `source`, which knows repositories.
	pub async fn load_with_worktrees(source: &str) -> Result<Self, Failure> {
		return Self::start(source, Exports::WORKTREE_EVENTS).await;
	}

	/// Loads `source`, which has a driver.
	pub async fn load_driver(source: &str) -> Result<Self, Failure> {
		return Self::start(source, Exports::DRIVER).await;
	}

	/// Loads a plugin whose `agents.detect` is `function`. What it returns
	/// becomes the version of the agent.
	pub async fn detecting(function: &str) -> Self {
		let source = format!(
			"const run = {function};
			const status = (version) => ({{ version, signIn: {{ tag: 'unknown' }}, support: {{ tag: 'supported' }} }});
			export const agents = {{ detect: (agent, settings) => {{
				const answer = run(agent, settings);
				return answer instanceof Promise ? answer.then(status) : status(answer);
			}} }};"
		);

		return Self::load(&source).await.expect("the plugin loads");
	}

	/// Loads a plugin whose driver has `functions`, and gives nothing in the
	/// others.
	pub async fn driving(functions: &str) -> Self {
		let source = format!(
			"export const agents = {{ detect: () => {{ throw new Error('not used'); }} }};
			const nothing = () => [];
			export const driver = {{
				start: nothing, onOutput: nothing, onCommand: nothing, onExit: nothing,
				listModels: nothing, onListingOutput: () => undefined,
				{functions}
			}};"
		);

		return Self::load_driver(&source).await.expect("the plugin loads");
	}

	pub fn host(&self) -> &Host {
		return self.store.data();
	}

	pub async fn detect(&mut self, agent: &str) -> Result<Status, Failure> {
		return self.detect_with(agent, &[]).await;
	}

	pub async fn detect_with(&mut self, agent: &str, settings: &[Setting]) -> Result<Status, Failure> {
		let call = self.runner.jade_host_agents().call_detect(&mut self.store, agent, settings);
		let status = within(call).await;

		return self.settle(status);
	}

	/// The version that `agents.detect` gives.
	pub async fn version(&mut self, agent: &str) -> Result<Option<String>, Failure> {
		return self.detect(agent).await.map(|status| return status.version);
	}

	pub async fn start_session(&mut self, session: &SessionStart) -> Result<Launch, Failure> {
		let call = self.runner.jade_host_driver().call_start(&mut self.store, session);
		let launch = within(call).await;

		return self.settle(launch);
	}

	pub async fn on_output(&mut self, line: &str) -> Result<Vec<Action>, Failure> {
		let call = self.runner.jade_host_driver().call_on_output(&mut self.store, "session", line);
		let actions = within(call).await;

		return self.settle(actions);
	}

	pub async fn on_command(&mut self, command: &Command) -> Result<Vec<Action>, Failure> {
		let call = self
			.runner
			.jade_host_driver()
			.call_on_command(&mut self.store, "session", command);
		let actions = within(call).await;

		return self.settle(actions);
	}

	pub async fn on_exit(&mut self, code: Option<i32>) -> Result<Vec<Action>, Failure> {
		let call = self.runner.jade_host_driver().call_on_exit(&mut self.store, "session", code);
		let actions = within(call).await;

		return self.settle(actions);
	}

	pub async fn list_models(&mut self, agent: &str) -> Result<Listing, Failure> {
		let call = self.runner.jade_host_driver().call_list_models(&mut self.store, agent, &[]);
		let listing = within(call).await;

		return self.settle(listing);
	}

	pub async fn on_listing_output(&mut self, line: &str) -> Result<Option<ListingAnswer>, Failure> {
		let call = self
			.runner
			.jade_host_driver()
			.call_on_listing_output(&mut self.store, "agent", line);
		let answer = within(call).await;

		return self.settle(answer);
	}

	pub async fn on_ended(&mut self, ended: &EndedProgram) -> Result<(), Failure> {
		let call = self.runner.jade_host_program_events().call_on_ended(&mut self.store, ended);
		within(call).await;

		return self.settle(());
	}

	pub async fn on_look(&mut self, look: &Look) -> Result<(), Failure> {
		let call = self.runner.jade_host_change_events().call_on_look(&mut self.store, look);
		within(call).await;

		return self.settle(());
	}

	pub async fn on_file(&mut self, request: &FileRequest) -> Result<(), Failure> {
		let call = self.runner.jade_host_change_events().call_on_file(&mut self.store, request);
		within(call).await;

		return self.settle(());
	}

	pub async fn on_list(&mut self, request: &ListRequest) -> Result<(), Failure> {
		let call = self.runner.jade_host_worktree_events().call_on_list(&mut self.store, request);
		within(call).await;

		return self.settle(());
	}

	pub async fn on_check(&mut self, request: &CheckRequest) -> Result<(), Failure> {
		let call = self.runner.jade_host_worktree_events().call_on_check(&mut self.store, request);
		within(call).await;

		return self.settle(());
	}

	async fn start(source: &str, exports: Exports) -> Result<Self, Failure> {
		let mut configuration = Config::new();
		configuration.max_wasm_stack(STACK_BYTES).async_stack_size(FIBER_BYTES);

		// Most of the time of a test goes into compiling the runner, not into running it.
		configuration.cranelift_opt_level(OptLevel::None);

		let engine = Engine::new(&configuration).expect("the engine starts");
		let component = Component::from_file(&engine, component()).expect("the component compiles");

		let mut linker = Linker::new(&engine);
		wasmtime_wasi::p2::add_to_linker_async(&mut linker).expect("WASI links");
		Runner::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| return host).expect("the host links");

		let mut store = Store::new(&engine, Host::default());
		let runner = within(Runner::instantiate_async(&mut store, &component, &linker)).await;

		within(runner.jade_runner_script().call_load(&mut store, source, exports)).await?;

		return Ok(Self { store, runner });
	}

	/// What the call gave, unless the plugin failed.
	fn settle<Answer>(&mut self, answer: Answer) -> Result<Answer, Failure> {
		return self.store.data_mut().failure.take().map_or(Ok(answer), Err);
	}
}

/// Where `devenv tasks run host:runner` leaves the component.
fn component() -> impl AsRef<Path> {
	let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("../wasm32-wasip2/debug/jade_runner.wasm");

	assert!(path.is_file(), "{} is missing. Build it with `devenv tasks run host:runner`", path.display());

	return path;
}

async fn within<Answer>(call: impl Future<Output = wasmtime::Result<Answer>>) -> Answer {
	return tokio::time::timeout(CALL_LIMIT, call)
		.await
		.unwrap_or_else(|_| panic!("the call took longer than {CALL_LIMIT:?}"))
		.expect("the runner does not trap");
}
