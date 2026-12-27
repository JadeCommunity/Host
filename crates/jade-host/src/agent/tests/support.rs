use crate::agent::AgentAccess;
use crate::agent::AgentRuntime;
use crate::agent::DEFAULT_LISTING_LIMIT;
use crate::agent::ListingOptions;
use crate::agent::SessionOptions;
use crate::agent::Sessions;
use crate::agent::add_session_methods;
use crate::agent_status::AgentStatuses;
use crate::agent_status::add_agent_methods;
use crate::changes::Changes;
use crate::changes::ChangesOptions;
use crate::changes::add_changes_methods;
use crate::configuration::Configuration;
use crate::configuration::SessionsConfiguration;
use crate::environment::HostEnvironment;
use crate::event_log::EVENT_LOG_FILE_NAME;
use crate::event_log::EventLog;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginOptions;
use crate::plugin_switch::PluginSwitches;
use crate::plugin_switch::add_plugin_methods;
use crate::project::Projects;
use crate::project::add_project_methods;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use crate::session_store::StoredProject;
use crate::settings::AllSettings;
use crate::settings::HostSettings;
use crate::settings::add_setting_methods;
use crate::socket::Router;
use crate::socket::Server;
use crate::socket::UnixSocketListener;
use crate::state::StateDirectory;
use crate::test_support::build_test_component;
use crate::test_support::build_test_program;
use crate::test_support::environment_with_folder;
use crate::test_support::runner_component;
use crate::test_support::within;
use jade_protocol::Capabilities;
use jade_protocol::ClientInformation;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::HOST_SETTINGS;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::InitializeParameters;
use jade_protocol::Message;
use jade_protocol::ProjectIdentifier;
use jade_protocol::PromptContent;
use jade_protocol::Request;
use jade_protocol::RequestIdentifier;
use jade_protocol::ResponsePayload;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SUBSCRIPTION_UPDATE_METHOD;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SubscribeParameters;
use jade_protocol::SubscribeResult;
use jade_protocol::SubscriptionUpdate;
use jade_protocol::TextContent;
use jade_protocol::Timestamp;
use jade_protocol::Update;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// The next idempotency key. The host keeps the keys of every client, so the
/// clients of a test share the count.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// The identifier of the agent of the scripted plugin.
pub const AGENT: &str = "scripted";

/// The program of the agent `absent`, which is not on the `PATH` until a test
/// writes it into the folder `bin` of the fixture.
pub const ABSENT_PROGRAM: &str = "jade-absent-agent";

/// The folder of the fixture that the host searches first for programs.
const BIN: &str = "bin";

/// The file of the fixture that holds the script of the scripted agent.
const SCRIPT: &str = "script.json";

/// The component of `test-plugins/scripted`, built once for all the tests.
fn scripted_component() -> &'static Path {
	static COMPONENT: OnceLock<PathBuf> = OnceLock::new();

	return COMPONENT.get_or_init(|| return build_test_component("scripted"));
}

/// The program of `test-plugins/scripted-agent`, built once for all the tests.
fn scripted_agent() -> &'static Path {
	static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

	return PROGRAM.get_or_init(|| return build_test_program("scripted-agent", "jade-scripted-agent"));
}

/// A host that serves the sessions of the scripted plugin on a socket, with
/// two projects. The scripted agent follows `script` (see
/// `test-plugins/scripted-agent`).
///
/// The plugin declares the agents `scripted`, `old`, `signed-out` and
/// `absent`, which detection tells apart (see `test-plugins/scripted`). The
/// list of agents is empty until a test calls `statuses.refresh()`.
pub struct Fixture {
	directory: TempDir,
	options: SessionOptions,
	listing: ListingOptions,
	limits: PluginLimits,
	socket: PathBuf,
	pub plugins: Arc<PluginHost>,
	pub sessions: Sessions,
	pub statuses: AgentStatuses,
	settings: Arc<HostSettings>,

	/// The configuration file of the host.
	configuration: Configuration,

	server: JoinHandle<()>,
}

/// What [`serve`] starts.
struct Served {
	plugins: Arc<PluginHost>,
	sessions: Sessions,
	statuses: AgentStatuses,
	settings: Arc<HostSettings>,
	socket: PathBuf,
	server: JoinHandle<()>,
}

impl Fixture {
	pub fn new(script: &Value) -> Self {
		return Self::with_options(script, SessionOptions::default());
	}

	pub fn with_options(script: &Value, options: SessionOptions) -> Self {
		return build_fixture(script, options, DEFAULT_LISTING_LIMIT, PluginLimits::default(), None, &Code::Component);
	}

	/// Adds a plugin with a `server.js` to the host, which starts again with it.
	pub async fn add_plugin(&mut self, identifier: &str, manifest: &str, server: &str) {
		let folder = self.directory.path().join("plugins").join(identifier);

		fs::create_dir_all(&folder).expect("the plugin folder");
		fs::write(folder.join("plugin.toml"), manifest).expect("the manifest");
		fs::write(folder.join("server.js"), server).expect("the server");
		self.restart().await;
	}

	/// A fixture whose listings of the models stop after `limit`.
	pub fn with_listing_limit(script: &Value, limit: Duration) -> Self {
		return build_fixture(
			script,
			SessionOptions::default(),
			limit,
			PluginLimits::default(),
			None,
			&Code::Component,
		);
	}

	/// A fixture whose plugin also declares the agent `agent`, such as
	/// `slow-detection` (see `test-plugins/scripted`), and whose calls into
	/// the plugin stop after `call_duration`.
	pub fn with_extra_agent(script: &Value, agent: &str, call_duration: Duration) -> Self {
		let limits = PluginLimits { call_duration, ..PluginLimits::default() };

		let options = SessionOptions::default();

		return build_fixture(script, options, DEFAULT_LISTING_LIMIT, limits, Some(agent), &Code::Component);
	}

	/// A fixture whose plugin runs `server`, a `server.js`, in place of the
	/// component of `test-plugins/scripted`.
	pub fn with_server(script: &Value, server: &str) -> Self {
		let limits = PluginLimits::default();
		let code = Code::Server(server);

		return build_fixture(script, SessionOptions::default(), DEFAULT_LISTING_LIMIT, limits, None, &code);
	}

	/// Lets this many started sessions work at the same time, until the host
	/// restarts.
	pub fn set_started_at_once(&self, sessions: i64) {
		let limit = toml::Value::Integer(sessions);

		self.settings
			.update(&BTreeMap::from([("sessions.started_at_once".to_owned(), limit)]));
	}

	/// Lets other sessions wake an agent this many times in a row, until the host
	/// restarts.
	pub fn set_wakes_in_a_row(&self, wakes: u64) {
		let limit = toml::Value::Integer(i64::try_from(wakes).expect("a small number"));

		self.settings
			.update(&BTreeMap::from([("sessions.wakes_in_a_row".to_owned(), limit)]));
	}

	/// Gives the scripted agent `script` from its next start on.
	pub fn write_script(&self, script: &Value) {
		fs::write(self.directory.path().join(SCRIPT), script.to_string()).expect("the script");
	}

	/// The folder where the agents run to list their models.
	pub fn listing_folder(&self) -> &Path {
		return &self.listing.folder;
	}

	/// The folder on the host's `PATH` where a test installs the agent
	/// `absent`.
	pub fn bin(&self) -> PathBuf {
		return self.directory.path().join(BIN);
	}

	/// The folders of the host's `PATH`.
	pub fn search_path(&self) -> Vec<PathBuf> {
		return environment_with_folder(&self.bin()).search_path();
	}

	/// Stops the host as `jade serve` does when a signal ends it, and starts
	/// another one on the same state directory, with the same plugins.
	pub async fn restart(&mut self) {
		self.sessions.shutdown().await;
		self.serve_again().await;
	}

	/// Restarts the host with `file` as its configuration file.
	pub async fn restart_with(&mut self, file: &str) {
		self.configuration = Configuration::parse(file).expect("a valid configuration");
		self.restart().await;
	}

	/// Starts another host on the same state directory, as one that crashed
	/// leaves it: this host stops serving, and its sessions neither end their
	/// turns nor save anything more. Returns those sessions, whose agents run
	/// until the caller drops them.
	pub async fn crash_and_restart(&mut self) -> Sessions {
		self.sessions.inner.storage.store.crash();

		return self.serve_again().await;
	}

	/// Stops serving, and serves from another host on the same state directory.
	/// Returns the sessions of the one before.
	async fn serve_again(&mut self) -> Sessions {
		self.server.abort();
		let _ = (&mut self.server).await;

		let served = serve(self.directory.path(), self.options, self.listing.clone(), self.limits, &self.configuration);

		self.plugins = served.plugins;
		self.statuses = served.statuses;
		self.settings = served.settings;
		self.socket = served.socket;
		self.server = served.server;

		return std::mem::replace(&mut self.sessions, served.sessions);
	}

	/// The folder of a project, where its agents run.
	pub fn folder(&self, project: &str) -> PathBuf {
		return self.directory.path().join(project);
	}

	/// The folder of the logs of the host.
	pub fn logs(&self) -> PathBuf {
		return self.directory.path().join("s/logs");
	}

	/// The folder that holds the folders of the sessions without a project.
	pub fn session_folders(&self) -> PathBuf {
		return self.directory.path().join("s/profiles/Default/session-folders");
	}

	/// A client that connected and initialized.
	pub async fn client(&self) -> Client {
		return Client::connect(&self.socket, None).await;
	}

	/// A client that connected and initialized with the name `name`
	/// (D-0097).
	pub async fn client_named(&self, name: &str) -> Client {
		return Client::connect(&self.socket, Some(name)).await;
	}

	/// Stops serving, and drops the sessions without shutting them down.
	pub fn drop_host(self) {
		self.server.abort();
	}
}

impl Drop for Fixture {
	fn drop(&mut self) {
		self.server.abort();
	}
}

/// What the scripted plugin of a fixture runs.
enum Code<'a> {
	/// The component of `test-plugins/scripted`.
	Component,

	/// A `server.js`.
	Server(&'a str),
}

/// A fixture whose scripted agent follows `script`, with the time limits of
/// `options`, listings that stop after `listing_limit`, the plugin's
/// `limits`, `extra_agent` declared after the usual agents, and `code` in the
/// plugin.
fn build_fixture(
	script: &Value,
	options: SessionOptions,
	listing_limit: Duration,
	limits: PluginLimits,
	extra_agent: Option<&str>,
	code: &Code,
) -> Fixture {
	// The socket path stays under the 104 bytes of macOS.
	let directory = tempfile::Builder::new()
		.prefix("ja")
		.tempdir_in("/tmp")
		.expect("a temporary folder");

	let root = directory.path();

	let script_path = root.join(SCRIPT);
	fs::write(&script_path, script.to_string()).expect("the script");

	let plugin = root.join("plugins/scripted");
	fs::create_dir_all(&plugin).expect("the plugin folder");

	let mut manifest = manifest(scripted_agent(), &script_path, extra_agent);

	match code {
		Code::Component => {
			fs::copy(scripted_component(), plugin.join("plugin.wasm")).expect("the component");
		}
		Code::Server(source) => {
			manifest = manifest.replace("component = \"plugin.wasm\"", "server = \"server.js\"");
			fs::write(plugin.join("server.js"), source).expect("the server");
		}
	}

	fs::write(plugin.join("plugin.toml"), manifest).expect("the manifest");

	for project in PROJECTS {
		fs::create_dir_all(root.join(project)).expect("the project folder");
	}

	fs::create_dir_all(root.join(BIN)).expect("the folder of programs");

	let listing = ListingOptions { folder: root.join("listing"), limit: listing_limit };
	let configuration = Configuration::default();
	let Served { plugins, sessions, statuses, settings, socket, server } =
		serve(root, options, listing.clone(), limits, &configuration);

	return Fixture {
		directory,
		options,
		listing,
		limits,
		socket,
		plugins,
		sessions,
		statuses,
		settings,
		configuration,
		server,
	};
}

/// The projects of a fixture, each with a folder of its name.
const PROJECTS: [&str; 2] = ["first", "second"];

/// Loads the plugins of `root`, opens its state directory and session store,
/// and serves the sessions on its socket, with what `configuration` says about the plugins.
fn serve(
	root: &Path,
	options: SessionOptions,
	listing: ListingOptions,
	limits: PluginLimits,
	configuration: &Configuration,
) -> Served {
	let environment = environment_with_folder(&root.join(BIN));

	let folders = PROJECTS.map(|project| return root.join(project));

	let plugin_options = PluginOptions::new(limits, environment.clone())
		.with_runner(runner_component())
		.with_program_folders(move || return folders.to_vec());

	let mut plugins = PluginHost::load_with_defaults(&[], Some(&root.join("plugins")), plugin_options)
		.expect("the plugin host loads");

	assert!(plugins.failures().is_empty(), "{:?}", plugins.failures());

	let state = StateDirectory::open(root.join("s")).expect("the state directory");
	let events = EventLog::open(&state.logs().join(EVENT_LOG_FILE_NAME)).expect("the log of the events");
	let store = SessionStore::open(&state.data().join(DATABASE_FILE_NAME)).expect("the store");
	let store = Arc::new(store.with_events(events));

	plugins.configure(configuration, &store.settings().expect("the stored settings read"));

	// The projects are named after their folders, and the host that restarts
	// finds them in the database.
	for project in PROJECTS {
		let identifier = ProjectIdentifier::new(project);

		if store.project(&identifier).expect("the store reads").is_none() {
			store
				.insert_project(&StoredProject {
					identifier,
					name: project.to_owned(),
					folder: root.join(project),
					created_at: Timestamp(1),
					icon: None,
					color: None,
				})
				.expect("the project is added");
		}
	}

	let projects = Projects::new(Arc::clone(&store));

	let plugins = Arc::new(plugins);
	let environment: Arc<HostEnvironment> = Arc::new(environment);
	let statuses = AgentStatuses::new(Arc::clone(&plugins), Arc::clone(&environment), listing);

	let listener = UnixSocketListener::bind_in(&state).expect("the socket");
	let socket = listener.path().to_path_buf();

	let settings = HostSettings::new(
		&SessionsConfiguration::default(),
		&store.plugin_settings(HOST_SETTINGS).expect("the stored settings read"),
	);

	let access = AgentAccess { program: PathBuf::from("/nonexistent/jade"), socket: socket.clone() };

	let sessions = Sessions::new(
		AgentRuntime { plugins: Arc::clone(&plugins), environment, statuses: statuses.clone(), access: Some(access) },
		state.session_folders().expect("the folder of the data"),
		options,
		Arc::clone(&settings),
		Arc::clone(&store),
	)
	.expect("the sessions load");

	let all_settings = AllSettings::new(
		Arc::clone(&plugins),
		configuration.plugins.clone(),
		Arc::clone(&settings),
		Arc::clone(&store),
		statuses.clone(),
	);

	let changes = Changes::new(Arc::clone(&plugins), sessions.clone(), store, changes_options());

	let switches = Arc::new(PluginSwitches {
		plugins: Arc::clone(&plugins),
		settings: Arc::clone(&all_settings),
		sessions: sessions.clone(),
		statuses: statuses.clone(),
		changes: changes.clone(),
		changing: Mutex::default(),
	});

	let router = add_changes_methods(Router::new(), &changes);
	let router = add_setting_methods(add_plugin_methods(router, &switches), &all_settings);
	let router = add_session_methods(add_agent_methods(router, &statuses), &sessions);
	let server = Server::new(add_project_methods(router, &projects, &sessions));

	let server = tokio::spawn(async move {
		let _ = server.serve(listener).await;
	});

	return Served { plugins, sessions, statuses, settings, socket, server };
}

/// Short times, so that no test waits for seconds.
fn changes_options() -> ChangesOptions {
	return ChangesOptions {
		answer_limit: Duration::from_secs(3),
		edit_moment: Duration::from_millis(200),
		look_interval: Duration::from_millis(400),
	};
}

fn manifest(agent: &Path, script: &Path, extra_agent: Option<&str>) -> String {
	let extra = extra_agent.map_or_default(|identifier| {
		return format!(
			r#"
[[agents]]
identifier = "{identifier}"
name = "{identifier}"
program = "{program}"
arguments = ["--script", "{script}"]
"#,
			program = agent.display(),
			script = script.display(),
		);
	});

	let usual = format!(
		r#"
identifier = "scripted"
name = "Scripted"
version = "0.1.0"
host_api_version = "0.7.0"
exports = ["driver"]
component = "plugin.wasm"

[[agents]]
identifier = "{AGENT}"
name = "Scripted agent"
program = "{program}"
arguments = ["--script", "{script}"]
session_tools = true

[[agents]]
identifier = "old"
name = "Old agent"
program = "{program}"
arguments = ["--script", "{script}"]

[[agents]]
identifier = "signed-out"
name = "Signed-out agent"
program = "{program}"
arguments = ["--script", "{script}"]

[[agents]]
identifier = "absent"
name = "Absent agent"
program = "{ABSENT_PROGRAM}"
install_hint = "Install the absent agent with `install-absent`."
"#,
		program = agent.display(),
		script = script.display(),
	);

	return usual + &extra;
}

/// A client of the socket. It keeps the updates that arrive while it waits for
/// a response.
pub struct Client {
	reader: OwnedReadHalf,
	writer: OwnedWriteHalf,
	next_identifier: i64,
	pending: VecDeque<SubscriptionUpdate<Update>>,
}

impl Client {
	/// A client of the socket at `socket`, connected and initialized, with
	/// `name` when it gives one.
	pub async fn connect(socket: &Path, name: Option<&str>) -> Self {
		let stream = within(UnixStream::connect(socket)).await.expect("the client connects");
		let (reader, writer) = stream.into_split();

		let mut client = Self { reader, writer, next_identifier: 1, pending: VecDeque::new() };

		let parameters = InitializeParameters {
			versions: SUPPORTED_VERSIONS,
			capabilities: Capabilities::default(),
			client: name.map(|name| return ClientInformation { name: name.to_owned() }),
		};

		client
			.call(INITIALIZE_METHOD, &parameters)
			.await
			.expect("the host initializes the client");

		return client;
	}

	/// Calls a method. Methods that change state get an idempotency key.
	pub async fn call<P>(&mut self, method: &str, parameters: &P) -> Result<Value, ErrorObject>
	where
		P: serde::Serialize + Sync,
	{
		let identifier = RequestIdentifier::Number(self.next_identifier);
		self.next_identifier += 1;

		let parameters = serde_json::to_value(parameters).expect("the parameters encode");
		let key = format!("key-{}", NEXT_KEY.fetch_add(1, Ordering::Relaxed));
		let request = Request::new(identifier.clone(), method, Some(parameters)).with_idempotency_key(key);

		let frame = Frame::from_json(&request).expect("the request encodes");
		within(write_frame(&mut self.writer, &frame))
			.await
			.expect("the request is sent");

		loop {
			match self.receive().await {
				Message::Response(response) if response.identifier.as_ref() == Some(&identifier) => {
					return match response.payload {
						ResponsePayload::Success { result } => Ok(result),
						ResponsePayload::Failure { error } => Err(error),
					};
				}
				Message::Notification(notification) if notification.method == SUBSCRIPTION_UPDATE_METHOD => {
					self.pending.push_back(decode_update(notification.parameters));
				}
				other => panic!("unexpected message {other:?}"),
			}
		}
	}

	/// Calls a method and decodes its result.
	pub async fn call_ok<P, R>(&mut self, method: &str, parameters: &P) -> R
	where
		P: serde::Serialize + Sync,
		R: DeserializeOwned,
	{
		let result = self
			.call(method, parameters)
			.await
			.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));

		return serde_json::from_value(result).expect("the result decodes");
	}

	/// Creates a session of the scripted agent in `project`, and subscribes to
	/// its topic from its first update.
	pub async fn create(&mut self, project: &str) -> Session {
		let session: Session = self
			.call_ok("session/create", &json!({ "project": project, "agent": AGENT }))
			.await;

		self.subscribe(&session.identifier).await;

		return session;
	}

	/// Creates a session of the scripted agent without a project, and
	/// subscribes to its topic from its first update.
	pub async fn create_without_project(&mut self) -> Session {
		let session: Session = self.call_ok("session/create", &json!({ "agent": AGENT })).await;

		self.subscribe(&session.identifier).await;

		return session;
	}

	/// Subscribes to the topic of a session, from its first update.
	pub async fn subscribe(&mut self, session: &SessionIdentifier) {
		let parameters = SubscribeParameters { topic: format!("session/{session}"), last_sequence: Some(0) };

		let _: Value = self.call_ok(SUBSCRIBE_METHOD, &parameters).await;
	}

	/// Sends a prompt with one text block.
	pub async fn prompt(&mut self, session: &SessionIdentifier, text: &str) -> Result<Value, ErrorObject> {
		let prompt = vec![PromptContent::Text(TextContent::new(text))];

		return self
			.call("session/prompt", &json!({ "session": session, "prompt": prompt }))
			.await;
	}

	/// Deletes a session as a person does who agreed to whatever goes with it.
	pub async fn delete(&mut self, session: &SessionIdentifier) -> Result<Value, ErrorObject> {
		let agreed = json!({ "works": true, "started": 100, "startedWorking": 100 });

		return self
			.call("session/delete", &json!({ "session": session, "agreed": agreed }))
			.await;
	}

	/// Subscribes to `topic` from `last_sequence`.
	pub async fn subscribe_from(&mut self, topic: &str, last_sequence: Option<u64>) -> SubscribeResult {
		let parameters = SubscribeParameters { topic: topic.to_owned(), last_sequence };

		return self.call_ok(SUBSCRIBE_METHOD, &parameters).await;
	}

	/// The next update of the subscriptions.
	pub async fn next_update(&mut self) -> Update {
		return self.next_numbered().await.payload;
	}

	/// The next update of the subscriptions, with its subscription and its
	/// sequence number.
	pub async fn next_numbered(&mut self) -> SubscriptionUpdate<Update> {
		if let Some(update) = self.pending.pop_front() {
			return update;
		}

		return match self.receive().await {
			Message::Notification(notification) if notification.method == SUBSCRIPTION_UPDATE_METHOD => {
				decode_update(notification.parameters)
			}
			other => panic!("unexpected message {other:?}"),
		};
	}

	/// Reads updates until one matches, and returns every update read, the
	/// matching one last.
	pub async fn updates_until(&mut self, mut matches: impl FnMut(&Update) -> bool) -> Vec<Update> {
		let mut updates = Vec::new();

		loop {
			let update = self.next_update().await;
			let found = matches(&update);

			updates.push(update);

			if found {
				return updates;
			}
		}
	}

	async fn receive(&mut self) -> Message {
		let frame = within(read_frame(&mut self.reader))
			.await
			.expect("the frame reads")
			.expect("the host keeps the connection open");

		let Frame::Text(text) = frame else {
			panic!("the host sent a binary frame");
		};

		return Message::parse(&text).expect("the message parses");
	}
}

fn decode_update(parameters: Option<Value>) -> SubscriptionUpdate<Update> {
	return serde_json::from_value(parameters.expect("an update has parameters")).expect("the update decodes");
}

/// A short limit for the start of a session, so that a test does not wait 120
/// seconds.
pub fn short_start_limit() -> SessionOptions {
	return SessionOptions { start_limit: Duration::from_millis(500), ..SessionOptions::default() };
}
