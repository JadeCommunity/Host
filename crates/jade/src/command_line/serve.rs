use super::ServeArguments;
use super::ServeError;
use crate::default_plugins::DEFAULT_PLUGINS;
use crate::default_plugins::RUNNER;
use jade_host::agent::ListingOptions;
use jade_host::agent::ProjectFolders;
use jade_host::agent::SessionOptions;
use jade_host::agent::Sessions;
use jade_host::agent::add_session_methods;
use jade_host::agent_status::AgentStatuses;
use jade_host::agent_status::add_agent_methods;
use jade_host::configuration::Configuration;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::PLUGIN_LOG_FILE_NAME;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginLog;
use jade_host::plugin::PluginOptions;
use jade_host::project::Projects;
use jade_host::project::add_project_methods;
use jade_host::session_store::DATABASE_FILE_NAME;
use jade_host::session_store::SessionStore;
use jade_host::session_store::StoredSettings;
use jade_host::settings::ProfileSettings;
use jade_host::settings::add_setting_methods;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::UnixSocketListener;
use jade_host::state::DEFAULT_PROFILE;
use jade_host::state::HostLock;
use jade_host::state::StateDirectory;
use jade_host::state::StateError;
use jade_host::status::StatusSources;
use jade_host::status::add_host_status;
use jade_host::status::host_status;
use jade_host::stop::StopRequest;
use jade_host::stop::add_host_stop;
use jade_protocol::location::socket_path_in;
use std::io;
use std::sync::Arc;
use tokio::signal::unix::Signal;
use tokio::signal::unix::SignalKind;
use tokio::signal::unix::signal;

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
		tokio::select! {
			_ = self.terminate.recv() => {}
			_ = self.interrupt.recv() => {}
		}
	}
}

/// What the host builds after it holds the socket: the captured environment
/// and the plugins, with their settings read from the configuration.
struct Loaded {
	environment: HostEnvironment,
	plugins: PluginHost,
}

/// Runs the host until a signal ends it, or until a client asks it to stop
/// while no session works.
///
/// The host takes the lock of the state directory first, so that a second host
/// for the same state directory stops at once, before it replaces a socket
/// file, runs the login shell or compiles the plugins. A client that connects meanwhile waits in the socket's queue until
/// the host serves.
pub(super) async fn serve(arguments: &ServeArguments) -> Result<(), ServeError> {
	// Installed first, so that a signal during the start still removes the socket.
	let mut shutdown = Shutdown::install().map_err(ServeError::Signals)?;

	let path = arguments.state.resolve().ok_or(ServeError::NoStateDirectory)?.path;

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
	let store = Arc::new(SessionStore::open(&state.profile(DEFAULT_PROFILE).join(DATABASE_FILE_NAME))?);
	let projects = Projects::new(Arc::clone(&store));
	let stored_settings = store.settings()?;
	let file_settings = configuration.plugins.clone();
	let log = PluginLog::open(&state.logs().join(PLUGIN_LOG_FILE_NAME)).map_err(ServeError::PluginLog)?;

	let loading = tokio::task::spawn_blocking(move || return load(&configuration, &stored_settings, log));

	let loaded = tokio::select! {
		() = shutdown.wait() => return Ok(()),
		loaded = loading => loaded??,
	};

	let status = host_status(&StatusSources {
		version: env!("CARGO_PKG_VERSION"),
		state_directory: &state,
		socket: listener.path(),
		plugins: &loaded.plugins,
		environment: &loaded.environment,
	});

	let plugins = Arc::new(loaded.plugins);
	let environment = Arc::new(loaded.environment);

	// Detecting runs each plugin's code, so a client that connects meanwhile
	// waits in the socket's queue, as it does while the plugins load. The
	// listings of the models go on in the background.
	let listing = ListingOptions::new(state.listing());

	let statuses = tokio::select! {
		() = shutdown.wait() => return Ok(()),
		statuses = AgentStatuses::detect(Arc::clone(&plugins), Arc::clone(&environment), listing) => statuses,
	};

	let settings = ProfileSettings::new(Arc::clone(&plugins), file_settings, Arc::clone(&store), statuses.clone());

	let sessions = Sessions::new(
		plugins,
		environment,
		statuses.clone(),
		Arc::clone(&projects) as Arc<dyn ProjectFolders>,
		state.session_folders(DEFAULT_PROFILE)?,
		session_options,
		store,
	)?;

	let stop = StopRequest::default();
	let work = sessions.clone();
	let router = add_host_status(Router::new(), status, move || return work.work());
	let router = add_host_stop(router, &sessions, &stop);
	let router = add_session_methods(add_agent_methods(router, &statuses), &sessions);
	let router = add_setting_methods(add_project_methods(router, &projects, &sessions), &settings);
	let server = Server::new(router);

	// Dropping the listener when this function returns removes the socket file.
	let result = tokio::select! {
		() = shutdown.wait() => Ok(()),
		() = stop.accepted() => Ok(()),
		result = server.serve(listener) => result.map_err(ServeError::Accept),
	};

	// The agents never outlive the host (D-0042).
	sessions.shutdown().await;

	return result;
}

/// Loads the plugins, and gives them their settings from `configuration` and
/// from `stored_settings`, the values that the profile keeps. They write to
/// `log`.
fn load(configuration: &Configuration, stored_settings: &StoredSettings, log: PluginLog) -> Result<Loaded, ServeError> {
	let environment = HostEnvironment::capture(&CaptureOptions::default(), &configuration.environment);

	let options = PluginOptions::new(PluginLimits::default(), environment.clone())
		.with_runner(RUNNER)
		.with_log(log);

	let mut plugins = PluginHost::load_with_defaults(DEFAULT_PLUGINS, None, options)?;

	plugins.configure(configuration, stored_settings);

	return Ok(Loaded { environment, plugins });
}
