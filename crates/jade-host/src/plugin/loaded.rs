use super::agent_files;
use super::background::BackgroundPrograms;
use super::background::Ended;
use super::background::ProgramBounds;
use super::bindings::changes::exports::jade::host::change_events::FileRequest;
use super::bindings::changes::exports::jade::host::change_events::Look;
use super::bindings::exports::jade::host::agents;
use super::bindings::exports::jade::host::driver;
use super::bindings::jade::host::settings;
use super::bindings::runner::jade::runner::reports::Level;
use super::bindings::worktrees::exports::jade::host::worktree_events::CheckRequest;
use super::bindings::worktrees::exports::jade::host::worktree_events::ListRequest;
use super::changes::read_answer;
use super::driver::DriverAction;
use super::driver::DriverCommand;
use super::driver::ListingAnswer;
use super::driver::ModelListing;
use super::driver::SessionLaunch;
use super::driver::SessionStart;
use super::driver::decode_actions;
use super::epoch::EpochTicker;
use super::error::CallError;
use super::error::LoadError;
use super::host::Loader;
use super::limits::PluginLimits;
use super::log::PluginLogger;
use super::manifest::Export;
use super::manifest::Interface;
use super::manifest::Manifest;
use super::manifest::SUPPORTED_HOST_API;
use super::programs::ProgramAccess;
use super::question::Answer;
use super::question::AskError;
use super::question::Question;
use super::runtime::PluginState;
use super::runtime::Running;
use super::runtime::Runtime;
use super::setting::SettingValue;
use super::settings::AgentLaunch;
use super::settings::PluginSettings;
use super::source::PluginFiles;
use super::source::PluginOrigin;
use super::view::DeclaredViewKind;
use super::worktrees::read_check;
use super::worktrees::read_repositories;
use crate::environment::HostEnvironment;
use jade_protocol::ChangedContent;
use jade_protocol::ChangesAnswer;
use jade_protocol::ChangesReadFileParameters;
use jade_protocol::Comparison;
use jade_protocol::ProjectRepositories;
use jade_protocol::SessionIdentifier;
use jade_protocol::WorktreeCheck;
use std::collections::BTreeMap;
use std::path::Component;
use std::path::Path;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::Weak;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::sync::MutexGuard;
use tokio::time::timeout;
use wasmtime::Store;

/// A plugin that loaded: its manifest, and its code when it has any, which is a
/// component or a `server.js` in the runner (D-0112).
///
/// The host keeps two instances of the code, each created on its first
/// call (D-0055, D-0105). One drives the sessions of the plugin's agents and
/// keeps their state between calls. The other detects the agents and lists
/// their models, so a call of those that fails, or runs past its limit, drops
/// only that instance and leaves the state of the sessions alone. Calls into
/// one instance run one at a time, and neither instance waits for the other.
///
/// Every failed call goes to the log of the plugin.
///
/// Each call reads the settings that the plugin has when it starts, so a
/// change of a setting reaches the next call without a new instance.
pub struct Plugin {
	manifest: Manifest,
	origin: PluginOrigin,
	limits: PluginLimits,
	environment: Arc<HostEnvironment>,
	log: PluginLogger,
	runtime: Option<Runtime>,
	icons: BTreeMap<String, String>,
	view_icons: BTreeMap<DeclaredViewKind, String>,
	settings: RwLock<Arc<PluginSettings>>,

	/// The instance that drives the sessions.
	sessions: Mutex<Option<Running>>,

	/// The instance that detects the agents and lists their models. It also starts
	/// the programs that run beside the plugin, and hears of their end.
	detection: Mutex<Option<Running>>,

	instantiations: AtomicU64,
	programs: Arc<ProgramBounds>,

	/// The number of the last question that the plugin answers later.
	questions: AtomicU32,

	/// Declared last, so that it stops after the instances. A call that tells the plugin
	/// of a program can outlive the host of the plugins.
	_ticker: Arc<EpochTicker>,
}

impl Plugin {
	/// Checks `manifest` against the host of `loader` and loads its code, which it
	/// reads from `files`.
	pub(super) fn load(
		loader: &Loader,
		files: &PluginFiles,
		origin: PluginOrigin,
		mut manifest: Manifest,
	) -> Result<Arc<Self>, LoadError> {
		if !manifest.targets_supported_host_api() {
			let supported: Vec<String> = SUPPORTED_HOST_API
				.iter()
				.map(|(major, minor)| return format!("{major}.{minor}.x"))
				.collect();

			return Err(LoadError::UnsupportedHostAPI {
				requested: manifest.host_api_version,
				supported: supported.join(", "),
			});
		}

		let runtime = Runtime::load(loader.engine, &loader.runner, files, &manifest)?;

		agent_files::place(files, &mut manifest, loader.agent_files.as_deref())?;

		return Ok(Arc::new_cyclic(|plugin| Self {
			settings: RwLock::new(Arc::new(PluginSettings::defaults(&manifest))),
			icons: read_icons(files, &manifest),
			view_icons: manifest
				.views
				.iter()
				.filter_map(|view| return Some((view.kind, read_icon(files, view.icon.as_deref()?)?)))
				.collect(),
			log: loader.log.of_plugin(&manifest.identifier),
			manifest,
			origin,
			limits: loader.limits,
			environment: Arc::clone(&loader.environment),
			runtime,
			sessions: Mutex::new(None),
			detection: Mutex::new(None),
			instantiations: AtomicU64::new(0),
			programs: Arc::new(ProgramBounds::new(loader.programs.clone(), Weak::clone(plugin))),
			questions: AtomicU32::new(0),
			_ticker: Arc::clone(&loader.ticker),
		}));
	}

	/// What the plugin declares.
	#[must_use]
	pub const fn manifest(&self) -> &Manifest {
		return &self.manifest;
	}

	/// The SVG document of the icon of the agent with this identifier, when the
	/// manifest declares an icon and the file could be read at load time.
	#[must_use]
	pub fn agent_icon(&self, agent: &str) -> Option<&str> {
		return self.icons.get(agent).map(String::as_str);
	}

	/// The SVG document of the icon of the view of this kind, as
	/// [`agent_icon`](Self::agent_icon) gives that of an agent.
	#[must_use]
	pub fn view_icon(&self, kind: DeclaredViewKind) -> Option<&str> {
		return self.view_icons.get(&kind).map(String::as_str);
	}

	/// The settings of the plugin as they are now: the defaults until the host
	/// reads the configuration (see `PluginHost::configure`).
	#[must_use]
	pub fn settings(&self) -> Arc<PluginSettings> {
		// A panic cannot leave the settings half written: a write replaces the `Arc` whole.
		return Arc::clone(&self.settings.read().unwrap_or_else(PoisonError::into_inner));
	}

	/// Gives the plugin the settings that the host worked out. The calls that
	/// start after it read them, and the instance stays.
	pub(crate) fn set_settings(&self, settings: PluginSettings) {
		*self.settings.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(settings);
	}

	/// Whether the plugin is on (T-0246).
	#[must_use]
	pub fn is_on(&self) -> bool {
		return self.settings().switch().enabled;
	}

	/// Ends what runs of a plugin that is off: its two instances, with all that they
	/// keep, and the programs that it started (T-0241). The caller ended its sessions
	/// first, because their last calls still need the instance. It waits for a detection
	/// that runs.
	pub(crate) async fn unload(&self) {
		*self.sessions.lock().await = None;

		let detection = self.detection.lock().await.take();

		if let Some(running) = detection {
			running.shut_down().await;
		}
	}

	/// Tells the plugin that a program which it started is over (T-0241). Nothing
	/// happens when the plugin released the program, and when the instance that started
	/// it is gone. A call that fails is in the log, and follows the rules of
	/// [`detect`](Self::detect).
	pub(super) async fn tell_ended(self: Arc<Self>, ended: Ended) {
		let Ok(mut slot) = self.detection().await else {
			return;
		};

		let Some(mut running) = slot.take_if(|running| return running.is_waiting_for(ended.program)) else {
			return;
		};

		let agent_program = self.settings().agent_program(&self.manifest);
		let outcome = running.on_ended(ended, agent_program, &self.limits).await;

		// The log has the error, and nobody waits for the answer.
		let _ = self.give_back(&mut slot, running, outcome, "program-events.on-ended");
	}

	/// What starts the agent with this identifier, with the standard settings of
	/// the plugin applied. Nothing when the plugin does not declare the agent.
	#[must_use]
	pub fn launch(&self, agent: &str) -> Option<AgentLaunch> {
		return self.driver_launch(agent, &[], &BTreeMap::new());
	}

	/// What starts the agent with this identifier for one run of the driver, a
	/// session or the listing of the models, with the `arguments` and the
	/// `environment` that the driver returned for it. Nothing when the plugin does
	/// not declare the agent.
	#[must_use]
	pub fn driver_launch(
		&self,
		agent: &str,
		arguments: &[String],
		environment: &BTreeMap<String, String>,
	) -> Option<AgentLaunch> {
		let declaration = self
			.manifest
			.agents
			.iter()
			.find(|declaration| return declaration.identifier == agent)?;

		return Some(AgentLaunch::new(declaration, &self.settings().standard(), arguments, environment));
	}

	/// Whether the plugin can drive the sessions of its agents: it has code and
	/// its manifest declares the driver (D-0080).
	#[must_use]
	pub fn has_driver(&self) -> bool {
		return self.runtime.is_some() && self.manifest.has_export(Export::Driver);
	}

	/// Where the plugin was loaded from.
	#[must_use]
	pub const fn origin(&self) -> &PluginOrigin {
		return &self.origin;
	}

	/// Whether the plugin has an instance in memory, for its sessions or for
	/// detection. It waits for the calls that are running, because each call
	/// holds its instance.
	pub async fn has_instance(&self) -> bool {
		let sessions = self.sessions.lock().await.is_some();
		let detection = self.detection.lock().await.is_some();

		return sessions || detection;
	}

	/// How many instances the host has created for the plugin. An instance
	/// that failed a call is dropped, and the next call creates another.
	#[must_use]
	pub fn instantiation_count(&self) -> u64 {
		return self.instantiations.load(Ordering::Relaxed);
	}

	/// Asks the plugin about an agent, in the instance for detection, which is
	/// created if there is none. The plugin gets its settings with the
	/// question, and the program of its agent runs as the person set it, with
	/// the agent's variables (D-0085).
	///
	/// A call that fails drops its instance, so the next call starts a fresh
	/// one, unless the plugin itself answered with an error
	/// ([`CallError::discards_instance`]). So does a call that the host drops
	/// before it ends, for example when the caller gives up: the call holds the
	/// instance while it runs and hands it back when it ends. The instance that
	/// drives the sessions stays.
	///
	/// # Errors
	///
	/// Returns an error when the plugin has no code, when its code does not load,
	/// when the call passes its memory or time limit, or when the plugin throws
	/// or traps.
	pub async fn detect(&self, agent: &str) -> Result<agents::Status, CallError> {
		let current = self.settings();
		let settings = interface_settings(&current);
		let agent_program = current.agent_program(&self.manifest);
		drop(current);

		let mut slot = self.detection().await?;
		let mut running = self.take_instance(&mut slot).await?;

		let status = running.detect(agent, &settings, agent_program, &self.limits).await;
		let status = self.give_back(&mut slot, running, status, "agents.detect");
		drop(slot);

		return status;
	}

	/// Tells the driver that a session starts or resumes, with the settings of
	/// the plugin, and gets what starts the agent's process (D-0080).
	///
	/// The calls of a session run in the instance that drives the sessions,
	/// and follow the rules of [`detect`](Self::detect): a call that fails
	/// drops that instance, and with it the state of every session. They reach
	/// no program. An answer that the host refuses is an error, and the
	/// instance stays, since the call itself ended.
	///
	/// # Errors
	///
	/// Returns an error when the plugin has no driver, when the call fails as
	/// [`detect`](Self::detect) can, or when the host refuses what the driver
	/// returned.
	pub async fn start_session(&self, start: &SessionStart) -> Result<SessionLaunch, CallError> {
		let session = start.to_interface(interface_settings(&self.settings()));

		return self
			.call_driver(
				self.sessions.lock().await,
				"driver.start",
				async |driver, store| return driver.call_start(store, &session).await,
				|launch| return SessionLaunch::decode(launch, &self.manifest.identifier, &start.session),
			)
			.await;
	}

	/// Gives the driver a line that the agent of `session` wrote to its
	/// standard output, without the line feed, and gets the actions to carry
	/// out, in order.
	///
	/// # Errors
	///
	/// Returns an error as [`start_session`](Self::start_session) does.
	pub async fn on_output(&self, session: &SessionIdentifier, line: &str) -> Result<Vec<DriverAction>, CallError> {
		return self
			.call_driver(
				self.sessions.lock().await,
				"driver.on-output",
				async |driver, store| return driver.call_on_output(store, session.as_str(), line).await,
				|actions| return decode_actions(actions, &self.manifest.identifier, session),
			)
			.await;
	}

	/// Gives the driver a command of a person for `session`, and gets the
	/// actions to carry out, in order.
	///
	/// # Errors
	///
	/// Returns an error as [`start_session`](Self::start_session) does.
	pub async fn on_command(
		&self,
		session: &SessionIdentifier,
		command: &DriverCommand,
	) -> Result<Vec<DriverAction>, CallError> {
		let command = command.to_interface();

		return self
			.call_driver(
				self.sessions.lock().await,
				"driver.on-command",
				async |driver, store| return driver.call_on_command(store, session.as_str(), &command).await,
				|actions| return decode_actions(actions, &self.manifest.identifier, session),
			)
			.await;
	}

	/// Tells the driver that the agent's process of `session` ended, with its
	/// exit code, or with nothing when a signal ended it, and gets the actions
	/// to carry out, in order.
	///
	/// # Errors
	///
	/// Returns an error as [`start_session`](Self::start_session) does.
	pub async fn on_exit(
		&self,
		session: &SessionIdentifier,
		code: Option<i32>,
	) -> Result<Vec<DriverAction>, CallError> {
		return self
			.call_driver(
				self.sessions.lock().await,
				"driver.on-exit",
				async |driver, store| return driver.call_on_exit(store, session.as_str(), code).await,
				|actions| return decode_actions(actions, &self.manifest.identifier, session),
			)
			.await;
	}

	/// Says in the log of the plugin that its driver did not get a line that the
	/// agent of `session` wrote, because it was longer than `limit` bytes.
	pub fn miss_output(&self, session: &SessionIdentifier, limit: usize) {
		let text =
			format!("the session {session} goes on without a line of its agent that is longer than {limit} bytes");

		self.log.line(Level::Warning, &text);
	}

	/// Asks the plugin what changed where a session works, and waits up to `limit` for
	/// the answer (T-0242). The call runs in the instance for detection, and follows the
	/// rules of [`detect`](Self::detect).
	///
	/// # Errors
	///
	/// Returns an error when the call fails, and when the plugin says that it has no
	/// answer, gives none in time or gives one that is not valid.
	pub async fn look(&self, look: &LookRequest<'_>, limit: Duration) -> Result<ChangesAnswer, AskError> {
		let question = Question::Look(Look {
			number: self.next_question(),
			session: look.session.to_string(),
			folder: look.folder.to_string_lossy().into_owned(),
			comparison: look.comparison.to_string(),
			edited: look.edited.to_vec(),
			files: look.files,
		});

		return match self.ask(&question, limit).await? {
			Answer::Look(text) => read_answer(&text),
			Answer::Failed(problem) => Err(AskError::Failed(problem)),
			_ => Err(another_question()),
		};
	}

	/// Asks the plugin for the change of one file, as [`look`](Self::look) does.
	///
	/// # Errors
	///
	/// Returns an error as `look` does.
	pub async fn read_changed_file(
		&self,
		request: &ChangesReadFileParameters,
		limit: Duration,
	) -> Result<ChangedContent, AskError> {
		let question = Question::File(FileRequest {
			number: self.next_question(),
			session: request.changes.session.to_string(),
			comparison: request.changes.comparison.to_string(),
			repository: request.repository.clone(),
			path: request.path.clone(),
			old_path: request.old_path.clone(),
		});

		return match self.ask(&question, limit).await? {
			Answer::File(content) => Ok(content),
			Answer::Failed(problem) => Err(AskError::Failed(problem)),
			_ => Err(another_question()),
		};
	}

	/// Asks the plugin in which repositories a session of the project in `folder` can work,
	/// as [`look`](Self::look) does (T-0248).
	///
	/// # Errors
	///
	/// Returns an error as `look` does.
	pub async fn list_repositories(&self, folder: &Path, limit: Duration) -> Result<ProjectRepositories, AskError> {
		let question = Question::Repositories(ListRequest {
			number: self.next_question(),
			folder: folder.to_string_lossy().into_owned(),
		});

		return match self.ask(&question, limit).await? {
			Answer::Repositories(text) => read_repositories(&text),
			Answer::Failed(problem) => Err(AskError::Failed(problem)),
			_ => Err(another_question()),
		};
	}

	/// Asks the plugin what would be lost with the worktree in `folder` of the repository
	/// whose first folder is `repository`, as [`look`](Self::look) does.
	///
	/// # Errors
	///
	/// Returns an error as `look` does.
	pub async fn check_worktree(
		&self,
		repository: &str,
		folder: &str,
		limit: Duration,
	) -> Result<WorktreeCheck, AskError> {
		let question = Question::Worktree(CheckRequest {
			number: self.next_question(),
			repository: repository.to_owned(),
			folder: folder.to_owned(),
		});

		return match self.ask(&question, limit).await? {
			Answer::Worktree(text) => read_check(&text),
			Answer::Failed(problem) => Err(AskError::Failed(problem)),
			_ => Err(another_question()),
		};
	}

	/// Asks the driver how to run `agent` once so that it lists its models and
	/// its modes, with the settings of the plugin (T-0078, T-0152). The listing runs in the
	/// instance for detection, as [`detect`](Self::detect) does.
	///
	/// # Errors
	///
	/// Returns an error as [`start_session`](Self::start_session) does.
	pub async fn list_models(&self, agent: &str) -> Result<ModelListing, CallError> {
		let settings = interface_settings(&self.settings());

		return self
			.call_driver(
				self.detection().await?,
				"driver.list-models",
				async |driver, store| return driver.call_list_models(store, agent, &settings).await,
				|listing| return ModelListing::decode(listing, &self.manifest.identifier),
			)
			.await;
	}

	/// Gives the driver a line that `agent` wrote during a listing, without
	/// the line feed, and gets more to write to the agent, or what the agent
	/// offers once the driver has read it (T-0177). The call runs in the instance for detection, as [`list_models`](Self::list_models) does.
	///
	/// # Errors
	///
	/// Returns an error as [`start_session`](Self::start_session) does, and when
	/// the offer does not decode.
	pub async fn on_listing_output(&self, agent: &str, line: &str) -> Result<Option<ListingAnswer>, CallError> {
		return self
			.call_driver(
				self.detection().await?,
				"driver.on-listing-output",
				async |driver, store| return driver.call_on_listing_output(store, agent, line).await,
				|answer| {
					return answer
						.map(|answer| return ListingAnswer::decode(answer, &self.manifest.identifier))
						.transpose();
				},
			)
			.await;
	}

	fn next_question(&self) -> u32 {
		return self.questions.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
	}

	async fn ask(&self, question: &Question, limit: Duration) -> Result<Answer, AskError> {
		let mut slot = self.detection().await?;
		let mut running = self.take_instance(&mut slot).await?;

		let agent_program = self.settings().agent_program(&self.manifest);
		let asked = running.ask(question, agent_program, &self.limits).await;
		let answer = self.give_back(&mut slot, running, asked, question.function())?;
		drop(slot);

		// The other calls of the plugin go on meanwhile, and one of them answers.
		return timeout(limit, answer)
			.await
			.map_err(|_| return AskError::TimedOut(limit))?
			.map_err(|_| return AskError::Lost);
	}

	/// The place of the instance for detection, unless the plugin is off. Whoever turns it
	/// off then takes the place too, so no instance comes after that.
	async fn detection(&self) -> Result<MutexGuard<'_, Option<Running>>, CallError> {
		let slot = self.detection.lock().await;

		if !self.is_on() {
			return Err(CallError::Off { identifier: self.manifest.identifier.clone() });
		}

		return Ok(slot);
	}

	/// Runs `call`, a call of `function` of the driver, in the instance of `slot`,
	/// and reads what it returned with `decode`. The instance can take the next
	/// call while it reads.
	async fn call_driver<Answer, Decoded>(
		&self,
		mut slot: MutexGuard<'_, Option<Running>>,
		function: &str,
		call: impl AsyncFnOnce(&driver::Guest, &mut Store<PluginState>) -> wasmtime::Result<Answer>,
		decode: impl FnOnce(Answer) -> Result<Decoded, CallError>,
	) -> Result<Decoded, CallError> {
		let (mut running, driver) = self.take_driver(&mut slot).await?;

		let answer = running.call_driver(&driver, call, &self.limits).await;
		let answer = self.give_back(&mut slot, running, answer, function)?;
		drop(slot);

		return self.logged(function, decode(answer));
	}

	/// Takes the instance out of `slot` for one call, creating it if there is
	/// none. The caller gives it back when the call ended
	/// ([`give_back`](Self::give_back)). Until then the slot is empty, and a next
	/// call starts a fresh instance.
	async fn take_instance(&self, slot: &mut Option<Running>) -> Result<Running, CallError> {
		let runtime = self
			.runtime
			.as_ref()
			.ok_or_else(|| return CallError::NoCode { identifier: self.manifest.identifier.clone() })?;

		return match slot.take() {
			Some(running) => Ok(running),
			None => self.start(runtime).await,
		};
	}

	/// Takes the instance out of `slot` for one call of its driver, as
	/// [`take_instance`](Self::take_instance) does.
	async fn take_driver(&self, slot: &mut Option<Running>) -> Result<(Running, driver::Guest), CallError> {
		let no_driver = || return CallError::NoDriver { identifier: self.manifest.identifier.clone() };

		if self.runtime.is_some() && !self.manifest.has_export(Export::Driver) {
			return Err(no_driver());
		}

		let running = self.take_instance(slot).await?;

		// The runtime loads the driver of every instance when the manifest declares it.
		let Some(driver) = running.driver() else {
			*slot = Some(running);

			return Err(no_driver());
		};

		return Ok((running, driver));
	}

	/// Puts `running` back into `slot` after a call of `function` that gave
	/// `outcome`, unless its error discards the instance.
	fn give_back<T>(
		&self,
		slot: &mut Option<Running>,
		running: Running,
		outcome: Result<T, CallError>,
		function: &str,
	) -> Result<T, CallError> {
		if !outcome.as_ref().is_err_and(CallError::discards_instance) {
			*slot = Some(running);
		}

		return self.logged(function, outcome);
	}

	/// Writes the error of `function` to the log of the plugin.
	fn logged<T>(&self, function: &str, outcome: Result<T, CallError>) -> Result<T, CallError> {
		return outcome.inspect_err(|error| self.log.failure(function, error));
	}

	async fn start(&self, runtime: &Runtime) -> Result<Running, CallError> {
		// The runner can always ask for programs, so a plugin that does not declare them reaches none.
		let mut programs = ProgramAccess::new(self.manifest.named_programs(), Arc::clone(&self.environment));
		programs.set_declared(self.manifest.interfaces.contains(&Interface::Programs));

		let bounds = self
			.manifest
			.interfaces
			.contains(&Interface::BackgroundPrograms)
			.then(|| return Arc::clone(&self.programs));

		let background = BackgroundPrograms::new(bounds);
		let state = PluginState::new(programs, background, self.log.clone(), &self.limits);

		self.instantiations.fetch_add(1, Ordering::Relaxed);

		return self.logged("starting an instance", runtime.start(state, &self.limits).await);
	}
}

fn another_question() -> AskError {
	return AskError::Invalid("it is for another question".to_owned());
}

/// What the host asks about the changes of a session.
pub struct LookRequest<'a> {
	pub session: &'a SessionIdentifier,

	/// The folder where the agent runs.
	pub folder: &'a Path,

	pub comparison: &'a Comparison,

	/// The files that the agent said it edited, the last one first.
	pub edited: &'a [String],

	/// Whether a client shows the files, and not only the marks.
	pub files: bool,
}

/// The settings that `settings` gives the plugin, as the host API passes them.
fn interface_settings(settings: &PluginSettings) -> Vec<settings::Setting> {
	return settings
		.iter()
		.filter_map(|(setting, value)| {
			let value = match value {
				SettingValue::Text(text) => settings::Value::Text(text.clone()),
				SettingValue::Number(number) => settings::Value::Number(*number),
				SettingValue::Integer(integer) => settings::Value::Integer(*integer),
				SettingValue::Boolean(boolean) => settings::Value::Boolean(*boolean),
				// Only the standard settings hold lists and tables, and the plugin does not get them.
				SettingValue::Arguments(_) | SettingValue::Variables(_) => return None,
			};

			return Some(settings::Setting { key: setting.key.clone(), value });
		})
		.collect();
}

/// Reads the icon that each agent of `manifest` declares, as SVG documents.
///
/// An icon is decoration, so one that cannot be read, is not text, or lies
/// outside the plugin's folder leaves the agent without an icon and does not
/// stop the plugin from loading.
fn read_icons(files: &PluginFiles, manifest: &Manifest) -> BTreeMap<String, String> {
	let mut icons = BTreeMap::new();

	for agent in &manifest.agents {
		if let Some(document) = agent.icon.as_deref().and_then(|icon| return read_icon(files, icon)) {
			icons.insert(agent.identifier.clone(), document);
		}
	}

	return icons;
}

/// Reads the SVG document at `icon`, a path inside the plugin's folder.
fn read_icon(files: &PluginFiles, icon: &str) -> Option<String> {
	let relative = Path::new(icon);

	if !relative.components().all(|part| return matches!(part, Component::Normal(_))) {
		return None;
	}

	return String::from_utf8(files.read(relative).ok()?.into_owned()).ok();
}
