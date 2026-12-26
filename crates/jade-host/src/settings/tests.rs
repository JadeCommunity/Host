//! The scenarios of T-0081, over the socket, with the driver of the tests.

use super::HostSettings;
use super::ProfileSettings;
use super::add_setting_methods;
use crate::agent::ListingOptions;
use crate::agent::tests::support::Client;
use crate::agent_status::AgentStatuses;
use crate::agent_status::add_agent_methods;
use crate::configuration::Configuration;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::SessionStart;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use crate::socket::Router;
use crate::socket::Server;
use crate::socket::UnixSocketListener;
use crate::state::DEFAULT_PROFILE;
use crate::state::StateDirectory;
use crate::test_support::build_test_component;
use crate::test_support::environment;
use crate::test_support::within;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentListResult;
use jade_protocol::AgentState;
use jade_protocol::ErrorObject;
use jade_protocol::HOST_SETTINGS;
use jade_protocol::Plan;
use jade_protocol::PluginSettings;
use jade_protocol::SessionIdentifier;
use jade_protocol::Setting;
use jade_protocol::SettingControl;
use jade_protocol::SettingListResult;
use jade_protocol::SettingSource;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use tempfile::TempDir;
use tokio::task::JoinHandle;

/// A plugin with the driver of the tests, an agent whose program is on the
/// `PATH`, and two settings.
const MANIFEST: &str = r#"
identifier = "driver"
name = "Driver"
version = "0.3.0"
host_api_version = "0.7.0"
interfaces = ["programs"]
programs = ["sh"]
exports = ["driver"]
component = "plugin.wasm"

[[agents]]
identifier = "test"
name = "Test"
program = "sh"

[[settings]]
key = "model"
title = "Model"
type = "text"
default = "small"

[[settings]]
key = "effort"
title = "Effort"
type = "integer"
default = 1
minimum = 1
maximum = 5
"#;

const PLUGIN: &str = "driver";

/// The component of `test-plugins/driver`, built once for all the tests.
fn driver_component() -> &'static Path {
	static COMPONENT: OnceLock<PathBuf> = OnceLock::new();

	return COMPONENT.get_or_init(|| return build_test_component("driver"));
}

/// A host that serves the settings and the agents of the driver plugin on a
/// socket, with `file` as its configuration file.
struct Fixture {
	directory: TempDir,
	configuration: Configuration,
	served: Served,
}

/// What a host serves, and where.
struct Served {
	plugins: Arc<PluginHost>,
	host: Arc<HostSettings>,
	socket: PathBuf,
	server: JoinHandle<()>,
}

impl Fixture {
	async fn new(file: &str) -> Self {
		// The socket path stays under the 104 bytes of macOS.
		let directory = tempfile::Builder::new()
			.prefix("ja")
			.tempdir_in("/tmp")
			.expect("a temporary folder");

		let plugin = directory.path().join("plugins").join(PLUGIN);
		fs::create_dir_all(&plugin).expect("the plugin folder");
		fs::copy(driver_component(), plugin.join("plugin.wasm")).expect("the component");
		fs::write(plugin.join("plugin.toml"), MANIFEST).expect("the manifest");

		let configuration = Configuration::parse(file).expect("a valid configuration");
		let served = serve(directory.path(), &configuration).await;

		return Self { directory, configuration, served };
	}

	/// Stops the host and starts another one on the same state directory.
	async fn restart(&mut self) {
		self.served.server.abort();
		let _ = (&mut self.served.server).await;

		self.served = serve(self.directory.path(), &self.configuration).await;
	}

	async fn client(&self) -> Client {
		return Client::connect(&self.served.socket, None).await;
	}

	/// The session database of the profile, which the host also has open.
	fn store(&self) -> SessionStore {
		let state = StateDirectory::open(self.directory.path().join("s")).expect("the state directory");

		return SessionStore::open(&state.profile(DEFAULT_PROFILE).join(DATABASE_FILE_NAME)).expect("the store");
	}
}

impl Drop for Fixture {
	fn drop(&mut self) {
		self.served.server.abort();
	}
}

/// Loads the plugins of `root` with their settings from `configuration` and
/// from the profile's database, detects the agents, and serves the methods of
/// the settings and of the agents, as `jade serve` does.
async fn serve(root: &Path, configuration: &Configuration) -> Served {
	let state = StateDirectory::open(root.join("s")).expect("the state directory");
	let store =
		Arc::new(SessionStore::open(&state.profile(DEFAULT_PROFILE).join(DATABASE_FILE_NAME)).expect("the store"));

	let mut plugins =
		PluginHost::load(&root.join("plugins"), PluginLimits::default(), environment()).expect("the plugins load");

	assert!(plugins.failures().is_empty(), "{:?}", plugins.failures());

	plugins.configure(configuration, &store.settings().expect("the stored settings read"));

	let plugins = Arc::new(plugins);
	let listing = ListingOptions::new(root.join("listing"));
	let statuses = within(AgentStatuses::detect(Arc::clone(&plugins), Arc::new(environment()), listing)).await;

	let host = HostSettings::new(
		&configuration.sessions,
		&store.plugin_settings(HOST_SETTINGS).expect("the stored settings read"),
	);

	let settings = ProfileSettings::new(
		Arc::clone(&plugins),
		configuration.plugins.clone(),
		Arc::clone(&host),
		store,
		statuses.clone(),
	);

	let listener = UnixSocketListener::bind_in(&state).expect("the socket");
	let socket = listener.path().to_path_buf();
	let server = Server::new(add_setting_methods(add_agent_methods(Router::new(), &statuses), &settings));

	let server = tokio::spawn(async move {
		let _ = server.serve(listener).await;
	});

	return Served { plugins, host, socket, server };
}

async fn set(client: &mut Client, key: &str, value: Option<Value>) -> Result<PluginSettings, ErrorObject> {
	let mut parameters = json!({ "plugin": PLUGIN, "key": key });

	if let Some(value) = value {
		parameters["value"] = value;
	}

	let result = client.call("setting/set", &parameters).await?;

	return Ok(serde_json::from_value(result).expect("the settings of the plugin decode"));
}

async fn listed(client: &mut Client) -> PluginSettings {
	let list: SettingListResult = client.call_ok("setting/list", &json!({})).await;

	return list
		.plugins
		.into_iter()
		.find(|plugin| return plugin.plugin.as_str() == PLUGIN)
		.expect("the plugin is listed");
}

fn setting<'a>(plugin: &'a PluginSettings, key: &str) -> &'a Setting {
	return plugin
		.settings
		.iter()
		.find(|setting| return setting.key == key)
		.unwrap_or_else(|| panic!("the setting {key}"));
}

fn text(setting: &Setting) -> &str {
	let SettingControl::Text(control) = &setting.control else {
		panic!("a text: {setting:?}");
	};

	return &control.value;
}

fn integer(setting: &Setting) -> i64 {
	let SettingControl::Integer(control) = &setting.control else {
		panic!("an integer: {setting:?}");
	};

	return control.value;
}

fn start() -> SessionStart {
	return SessionStart {
		session: SessionIdentifier::new("session-1"),
		agent: AgentIdentifier::new("test"),
		folder: "/projects/jade".to_owned(),
		agent_session: None,
		plan: Plan::default(),
		model: None,
		mode: None,
	};
}

#[tokio::test]
async fn settings_list_the_declared_ones_then_the_standard_ones_with_their_defaults() {
	let fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	let plugin = listed(&mut client).await;
	let keys: Vec<&str> = plugin.settings.iter().map(|setting| return setting.key.as_str()).collect();
	let sources: Vec<&SettingSource> = plugin.settings.iter().map(|setting| return &setting.source).collect();

	assert_eq!(keys, ["model", "effort", "program", "arguments", "environment"]);
	assert_eq!(sources, [&SettingSource::Default; 5]);
	assert_eq!(plugin.version, "0.3.0");
	assert!(!plugin.built_in, "a plugin of a folder does not come with Jade");
	assert_eq!(text(setting(&plugin, "program")), "sh");
}

#[tokio::test]
async fn settings_that_a_client_sets_survive_a_restart_and_reach_the_next_start_of_the_agent() {
	let mut fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	let returned = set(&mut client, "model", Some(json!({ "type": "text", "value": "large" })))
		.await
		.expect("the value is kept");

	set(&mut client, "environment", Some(json!({ "type": "variables", "value": { "JADE_PROOF": "1" } })))
		.await
		.expect("the value is kept");

	assert_eq!(setting(&returned, "model").source, SettingSource::Profile);
	assert_eq!(text(setting(&returned, "model")), "large");

	fixture.restart().await;
	let mut client = fixture.client().await;

	let listed = listed(&mut client).await;
	let plugin = fixture.served.plugins.plugin(PLUGIN).expect("the plugin");
	let launch = within(plugin.start_session(&start())).await;
	let launch = launch.expect("the driver starts the session");
	let agent = plugin
		.driver_launch("test", &launch.arguments, &launch.environment)
		.expect("the agent");

	assert_eq!(setting(&listed, "model").source, SettingSource::Profile);
	assert_eq!(text(setting(&listed, "model")), "large");
	assert_eq!(launch.environment.get("SETTING_model").map(String::as_str), Some("large"));
	assert_eq!(agent.environment.get("JADE_PROOF").map(String::as_str), Some("1"));
}

#[tokio::test]
async fn settings_that_the_file_sets_are_refused_with_an_error_that_says_so() {
	let fixture = Fixture::new("[plugins.driver.settings]\nmodel = \"medium\"\n").await;
	let mut client = fixture.client().await;

	let error = set(&mut client, "model", Some(json!({ "type": "text", "value": "large" })))
		.await
		.expect_err("the file wins");

	let plugin = listed(&mut client).await;

	assert_eq!(error.code, error_code::SETTING_SET_IN_FILE);
	assert!(error.message.contains("configuration file"), "{}", error.message);
	assert_eq!(error.data.as_ref().and_then(|data| return data.get("reason")), Some(&json!("settingSetInFile")));
	assert_eq!(setting(&plugin, "model").source, SettingSource::File);
	assert_eq!(text(setting(&plugin, "model")), "medium");

	let reset = set(&mut client, "model", None).await.expect_err("a reset is a change too");

	assert_eq!(reset.code, error_code::SETTING_SET_IN_FILE);
}

#[tokio::test]
async fn settings_reset_without_a_value_go_back_to_their_default_for_good() {
	let mut fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	set(&mut client, "effort", Some(json!({ "type": "integer", "value": 3 })))
		.await
		.expect("the value is kept");

	let reset = set(&mut client, "effort", None).await.expect("the value is forgotten");

	fixture.restart().await;
	let mut client = fixture.client().await;
	let restarted = listed(&mut client).await;

	for plugin in [&reset, &restarted] {
		assert_eq!(setting(plugin, "effort").source, SettingSource::Default);
		assert_eq!(integer(setting(plugin, "effort")), 1);
	}
}

#[tokio::test]
async fn settings_of_a_plugin_or_a_key_that_does_not_exist_are_refused() {
	let fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	let value = json!({ "type": "text", "value": "large" });
	let plugin = client
		.call("setting/set", &json!({ "plugin": "gone", "key": "model", "value": value }))
		.await
		.expect_err("no plugin has the identifier");

	let key = set(&mut client, "colour", Some(value))
		.await
		.expect_err("the plugin has no such setting");

	assert_eq!(plugin.code, error_code::PLUGIN_NOT_FOUND);
	assert_eq!(key.code, error_code::SETTING_NOT_FOUND);
}

#[tokio::test]
async fn settings_refuse_a_value_that_does_not_pass_the_check_and_change_nothing() {
	let fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	let values = [
		("effort", json!({ "type": "integer", "value": 9 }), "above the maximum 5"),
		("effort", json!({ "type": "text", "value": "high" }), "expected a integer, found a string"),
		("program", json!({ "type": "text", "value": " " }), "the program cannot be empty"),
		("environment", json!({ "type": "variables", "value": { "A=B": "1" } }), "cannot be the name of a variable"),
		("model", json!({ "type": "colour", "value": "red" }), "the type colour"),
	];

	for (key, value, problem) in values {
		let error = set(&mut client, key, Some(value)).await.expect_err("the value is refused");
		let found = error
			.data
			.as_ref()
			.and_then(|data| return data.get("problem"))
			.and_then(Value::as_str);

		assert_eq!(error.code, error_code::SETTING_VALUE_INVALID, "{key}");
		assert!(found.is_some_and(|found| return found.contains(problem)), "{key}: {found:?}");
	}

	let plugin = listed(&mut client).await;

	assert!(
		plugin
			.settings
			.iter()
			.all(|setting| return setting.source == SettingSource::Default)
	);
}

#[tokio::test]
async fn settings_topic_tells_subscribers_the_new_settings_of_the_plugin() {
	let fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	client.subscribe_from("settings", None).await;

	let Update::SettingsSnapshot(snapshot) = client.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	set(&mut client, "model", Some(json!({ "type": "text", "value": "large" })))
		.await
		.expect("the value is kept");

	let Update::SettingsPlugin(changed) = client.next_update().await else {
		panic!("the change reaches the subscribers");
	};

	assert_eq!(text(setting(&snapshot.plugins[0], "model")), "small");
	assert_eq!(text(setting(&changed, "model")), "large");
	assert_eq!(setting(&changed, "model").source, SettingSource::Profile);
}

#[tokio::test]
async fn settings_with_a_program_that_is_not_there_show_the_agent_as_missing_until_a_reset() {
	let fixture = Fixture::new("").await;
	let mut client = fixture.client().await;

	let agents: AgentListResult = client.call_ok("agent/list", &json!({})).await;
	client.subscribe_from("agents", Some(agents.sequence)).await;

	set(&mut client, "program", Some(json!({ "type": "text", "value": "/nonexistent/test-agent" })))
		.await
		.expect("the value is kept");

	let missing = client
		.updates_until(|update| return matches!(update, Update::Agent(agent) if agent.state == AgentState::Missing))
		.await;

	set(&mut client, "program", None).await.expect("the value is forgotten");

	client
		.updates_until(|update| return matches!(update, Update::Agent(agent) if agent.state == AgentState::Installed))
		.await;

	let Some(Update::Agent(agent)) = missing.last() else {
		panic!("the agent changed");
	};

	assert_eq!(agents.agents[0].state, AgentState::Installed);
	assert_eq!(agent.searched_path, ["/nonexistent/test-agent"]);
}

#[tokio::test]
async fn settings_that_the_profile_keeps_and_no_longer_pass_their_check_show_the_default_and_the_problem() {
	let mut fixture = Fixture::new("[plugins.driver.settings]\nmodel = 3\n").await;

	let store = fixture.store();
	let value = toml::Value::Integer(50);

	store.set_setting(PLUGIN, "effort", &value).expect("the value is kept");
	drop(store);

	fixture.restart().await;
	let mut client = fixture.client().await;
	let plugin = listed(&mut client).await;

	let effort = setting(&plugin, "effort");
	let model = setting(&plugin, "model");

	let effort_problem = effort.problem.as_deref().unwrap_or_default();
	let model_problem = model.problem.as_deref().unwrap_or_default();

	assert_eq!((effort.source.clone(), integer(effort)), (SettingSource::Profile, 1));
	assert!(effort_problem.contains("above the maximum 5"), "{effort_problem}");
	assert_eq!((model.source.clone(), text(model)), (SettingSource::File, "small"));
	assert!(model_problem.contains("expected a text"), "{model_problem}");
}

/// The limit of started sessions in `host`, and where it comes from.
fn limit(host: &PluginSettings) -> (i64, SettingSource) {
	let limit = setting(host, "sessions.started_at_once");

	return (integer(limit), limit.source.clone());
}

async fn set_limit(client: &mut Client, sessions: Option<i64>) -> Result<PluginSettings, ErrorObject> {
	let mut parameters = json!({ "plugin": HOST_SETTINGS, "key": "sessions.started_at_once" });

	if let Some(sessions) = sessions {
		parameters["value"] = json!({ "type": "integer", "value": sessions });
	}

	let result = client.call("setting/set", &parameters).await?;

	return Ok(serde_json::from_value(result).expect("the settings of the host decode"));
}

#[tokio::test]
async fn the_limit_of_started_sessions_is_a_setting_of_the_host_that_a_client_changes() {
	let mut fixture = Fixture::new("").await;
	let mut client = fixture.client().await;
	let mut other = fixture.client().await;

	other.subscribe_from("settings", None).await;

	let Update::SettingsSnapshot(snapshot) = other.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	let changed = set_limit(&mut client, Some(12)).await.expect("the limit changes");
	let too_many = set_limit(&mut client, Some(65)).await.expect_err("the limit has a maximum");

	let Update::SettingsHost(told) = other.next_update().await else {
		panic!("the change reaches the subscribers");
	};

	assert_eq!(snapshot.host.as_ref().map(limit), Some((8, SettingSource::Default)));
	assert_eq!(limit(&changed), (12, SettingSource::Profile));
	assert_eq!(told, changed);
	assert_eq!(too_many.code, error_code::SETTING_VALUE_INVALID);
	assert_eq!(fixture.served.host.started_at_once(), 12, "it holds at once");

	drop((client, other));
	fixture.restart().await;

	assert_eq!(fixture.served.host.started_at_once(), 12);

	let mut client = fixture.client().await;
	let reset = set_limit(&mut client, None).await.expect("the limit goes back");

	assert_eq!(limit(&reset), (8, SettingSource::Default));
}

#[tokio::test]
async fn a_limit_of_started_sessions_in_the_file_wins() {
	let fixture = Fixture::new(
		"[sessions]
started_at_once = 3
wakes_in_a_row = 7
",
	)
	.await;
	let mut client = fixture.client().await;
	let refused = set_limit(&mut client, Some(12)).await.expect_err("the file wins");

	assert_eq!(refused.code, error_code::SETTING_SET_IN_FILE);
	assert_eq!(fixture.served.host.started_at_once(), 3);
	assert_eq!(fixture.served.host.wakes_in_a_row(), 7);
}
