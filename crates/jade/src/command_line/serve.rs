use super::ServeArguments;
use super::ServeError;
use crate::default_plugins::DEFAULT_PLUGINS;
use crate::default_plugins::RUNNER;
use jade_host::agent::AgentAccess;
use jade_host::agent::AgentRuntime;
use jade_host::agent::ListingOptions;
use jade_host::agent::SessionOptions;
use jade_host::agent::Sessions;
use jade_host::agent::add_session_methods;
use jade_host::agent_status::AgentStatuses;
use jade_host::agent_status::add_agent_methods;
use jade_host::changes::Changes;
use jade_host::changes::ChangesOptions;
use jade_host::changes::add_changes_methods;
use jade_host::configuration::Configuration;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::event_log::EVENT_LOG_FILE_NAME;
use jade_host::event_log::EventLog;
use jade_host::files::FileSearch;
use jade_host::files::add_file_methods;
use jade_host::plugin::PLUGIN_LOG_FILE_NAME;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginLog;
use jade_host::plugin::PluginOptions;
use jade_host::plugin_switch::PluginSwitches;
use jade_host::plugin_switch::add_plugin_methods;
use jade_host::project::Projects;
use jade_host::project::add_project_methods;
use jade_host::session_store::DATABASE_FILE_NAME;
use jade_host::session_store::SessionStore;
use jade_host::session_store::StoredSettings;
use jade_host::settings::AllSettings;
use jade_host::settings::HostSettings;
use jade_host::settings::add_setting_methods;
use jade_host::socket::LaterRouter;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::UnixSocketListener;
use jade_host::state::HostLock;
use jade_host::state::StateDirectory;
use jade_host::state::StateError;
use jade_host::status::StatusSources;
use jade_host::status::add_host_status;
use jade_host::status::host_status;
use jade_host::stop::StopRequest;
use jade_host::stop::add_host_stop;
use jade_protocol::HOST_SETTINGS;
use jade_protocol::location::socket_path_in;
use std::env;
use std::future::pending;
use std::io;
use std::path;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::select;
use tokio::signal::unix::Signal;
use tokio::signal::unix::SignalKind;
use tokio::signal::unix::signal;
use tokio::sync::Mutex;
use tokio::task::spawn_blocking;

/// The signals that end the host.
struct Shutdown {
	terminate: Signal,
	interrupt: Signal,
}

impl Shutdown {
	fn install() -> io::Result<Self> {
		return Ok(Self { terminate: signal(SignalKind::terminate())?, interrupt: signal(SignalKind::interrupt())? });
	}

	async fn wait(&mut self) {
		select! {
			_ = self.terminate.recv() => {}
			_ = self.interrupt.recv() => {}
		}
	}
}

/// Runs the host until a signal ends it, or until a client asks it to stop
/// while no session works.
///
/// The host takes the lock of the state directory first, so that a second host
/// for the same state directory stops at once, before it replaces a socket
/// file, runs the login shell or compiles the plugins.
///
/// The sessions, their transcripts and the projects need neither, so a client
/// gets them at once. A request that needs the agents or the plugins waits
/// until those are there (T-0173).
pub(super) async fn serve(arguments: &ServeArguments) -> Result<(), ServeError> {
	// Installed first, so that a signal during the start still removes the socket.
	let mut shutdown = Shutdown::install().map_err(ServeError::Signals)?;

	let path = arguments.state.resolve()?.path;

	// The lock comes before everything else that touches the directory, and it
	// is declared before the listener, so it is released after the socket file
	// is removed. Only the host that holds it replaces a socket file and binds.
	let _lock = HostLock::acquire(&path).map_err(|error| match error {
		StateError::HostRunning { .. } => {
			ServeError::AlreadyRunning { socket: socket_path_in(&path), state_directory: path.clone() }
		}
		other => ServeError::State(other),
	})?;

	let configuration = Configuration::load(arguments.configuration.as_deref())?;
	let state = StateDirectory::open(path)?;
	let listener = UnixSocketListener::bind_in(&state)?;
	let session_options = SessionOptions::from(&configuration.sessions);
	// It only explains what the host did, so the host runs without it too.
	let events = EventLog::open(&state.logs().join(EVENT_LOG_FILE_NAME)).unwrap_or_default();
	let store = Arc::new(SessionStore::open(&state.data().join(DATABASE_FILE_NAME))?.with_events(events));
	let projects = Projects::new(Arc::clone(&store));
	let stored_settings = store.settings()?;
	let file_settings = configuration.plugins.clone();
	let host_settings = HostSettings::new(&configuration.sessions, &store.plugin_settings(HOST_SETTINGS)?);
	let log = PluginLog::open(&state.logs().join(PLUGIN_LOG_FILE_NAME)).map_err(ServeError::PluginLog)?;

	// The agents run in other folders, so the path cannot be relative.
	let agent_files = path::absolute(state.agent_files()).map_err(ServeError::AgentFiles)?;

	let sessions =
		Sessions::load(state.session_folders()?, session_options, Arc::clone(&host_settings), Arc::clone(&store))?;

	let stop = StopRequest::default();
	let later = LaterRouter::new();
	let router = add_host_stop(Router::new().later(later.clone()), &sessions, &stop);
	let router = add_project_methods(add_session_methods(router, &sessions), &projects, &sessions);
	let router = add_file_methods(router, &FileSearch::new(sessions.clone(), Arc::clone(&store)));
	let server = Server::new(router);
	let socket = listener.path().to_path_buf();

	let load_agents = async {
		let folders = Arc::clone(&store);
		// A folder that the host cannot find in its database is one that no plugin may use.
		let folders = move || return folders.folders().unwrap_or_default();
		let loading = spawn_blocking(move || return load(&configuration, &stored_settings, log, agent_files, folders));

		let (environment, plugins) = loading.await??;

		let status = host_status(&StatusSources {
			version: env!("CARGO_PKG_VERSION"),
			state_directory: &state,
			socket: &socket,
			plugins: &plugins,
			environment: &environment,
		});

		let plugins = Arc::new(plugins);
		let environment = Arc::new(environment);

		// The listings of the models go on in the background.
		let listing = ListingOptions::new(state.listing());
		let statuses = AgentStatuses::detect(Arc::clone(&plugins), Arc::clone(&environment), listing).await;
		let changes =
			Changes::new(Arc::clone(&plugins), sessions.clone(), Arc::clone(&store), ChangesOptions::default());

		let settings = AllSettings::new(Arc::clone(&plugins), file_settings, host_settings, store, statuses.clone());

		let work = sessions.clone();
		let router = add_host_status(Router::new(), status, Arc::clone(&plugins), move || return work.work());

		let switches = Arc::new(PluginSwitches {
			plugins: Arc::clone(&plugins),
			settings: Arc::clone(&settings),
			sessions: sessions.clone(),
			statuses: statuses.clone(),
			changes: changes.clone(),
			changing: Mutex::default(),
		});

		let router = add_plugin_methods(add_agent_methods(router, &statuses), &switches);
		let router = add_changes_methods(router, &changes);

		later.serve(add_setting_methods(router, &settings));
		// Without it the host runs, and no agent starts another.
		let access = agent_access(&socket).ok();

		sessions.run_agents_with(AgentRuntime { plugins, environment, statuses, access });

		// A host whose plugins cannot load stops, and otherwise it goes on.
		return pending().await;
	};

	// Dropping the listener when this function returns removes the socket file.
	let result = select! {
		() = shutdown.wait() => Ok(()),
		() = stop.accepted() => Ok(()),
		result = server.serve(listener) => result.map_err(ServeError::Accept),
		result = load_agents => result,
	};

	// The agents never outlive the host (D-0042).
	sessions.shutdown().await;

	return result;
}

/// Where an agent finds this host, which listens on `socket`. The agents run in
/// other folders, so none of the paths is relative.
pub(super) fn agent_access(socket: &Path) -> io::Result<AgentAccess> {
	return Ok(AgentAccess { program: env::current_exe()?, socket: path::absolute(socket)? });
}

/// The folder with the plugins that a test gives a debug build beside the default
/// ones. A release build has none, because a person cannot add a plugin yet.
fn test_plugins() -> Option<PathBuf> {
	if !cfg!(debug_assertions) {
		return None;
	}

	return env::var_os("JADE_TEST_PLUGINS").map(PathBuf::from);
}

/// Captures the environment and loads the plugins, which write to `log`. They
/// get their settings from `configuration` and from `stored_settings`, the values
/// that the host keeps. The files that their agents read go to `agent_files`,
/// and they start programs in the folders of `program_folders`.
fn load(
	configuration: &Configuration,
	stored_settings: &StoredSettings,
	log: PluginLog,
	agent_files: PathBuf,
	program_folders: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static,
) -> Result<(HostEnvironment, PluginHost), ServeError> {
	let environment = HostEnvironment::capture(&CaptureOptions::default(), &configuration.environment);

	let options = PluginOptions::new(PluginLimits::default(), environment.clone())
		.with_runner(RUNNER)
		.with_agent_files(agent_files)
		.with_program_folders(program_folders)
		.with_log(log);

	let mut plugins = PluginHost::load_with_defaults(DEFAULT_PLUGINS, test_plugins().as_deref(), options)?;

	plugins.configure(configuration, stored_settings);

	return Ok((environment, plugins));
}
