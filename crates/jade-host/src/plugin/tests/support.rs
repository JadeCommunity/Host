use crate::plugin::PLUGIN_LOG_FILE_NAME;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginLog;
use crate::plugin::PluginOptions;
use crate::test_support::build_test_component;

pub use crate::test_support::environment;
pub use crate::test_support::runner_component;
pub use crate::test_support::within;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use tempfile::TempDir;

/// The component of `test-plugins/behavior`, built once for all the tests.
pub fn behavior_component() -> &'static Path {
	static COMPONENT: OnceLock<PathBuf> = OnceLock::new();

	return COMPONENT.get_or_init(|| return build_test_component("behavior"));
}

/// The component of `test-plugins/driver`, built once for all the tests.
pub fn driver_component() -> &'static Path {
	static COMPONENT: OnceLock<PathBuf> = OnceLock::new();

	return COMPONENT.get_or_init(|| return build_test_component("driver"));
}

/// A manifest for a plugin with a `server.js`, whose agent runs `sh`. `extra`
/// holds more keys of the manifest.
pub fn server_manifest(identifier: &str, extra: &str) -> String {
	return format!(
		r#"
identifier = "{identifier}"
name = "Server"
version = "0.1.0"
host_api_version = "0.7.0"
server = "server.js"
{extra}

[[agents]]
identifier = "test"
name = "Test"
program = "sh"
"#
	);
}

/// The source of a plugin whose `agents.detect` is `function`. What it returns
/// becomes the version of the agent.
pub fn detecting(function: &str) -> String {
	return format!(
		"import {{ find, run }} from 'jade:host/programs';
		const limits = {{ timeoutMilliseconds: 5000, outputBytes: 1024 }};
		const version = {function};
		export const agents = {{ detect: async (agent) => (
			{{ version: String(await version(agent)), signIn: {{ tag: 'unknown' }}, support: {{ tag: 'supported' }} }}
		) }};"
	);
}

/// A manifest for the behavior component.
pub fn behavior_manifest(identifier: &str, host_api_version: &str, interfaces: &str, programs: &str) -> String {
	return format!(
		r#"
identifier = "{identifier}"
name = "Behavior"
version = "0.1.0"
host_api_version = "{host_api_version}"
interfaces = [{interfaces}]
programs = [{programs}]
component = "plugin.wasm"

[[agents]]
identifier = "count"
name = "Counter"
program = "counter"
"#
	);
}

/// The plugin of `host` with this identifier.
pub fn loaded<'host>(host: &'host PluginHost, identifier: &str) -> &'host Plugin {
	return host.plugin(identifier).expect("the plugin loaded");
}

/// The folder of plugins of one test.
pub struct Plugins {
	directory: TempDir,
}

impl Plugins {
	pub fn new() -> Self {
		return Self { directory: tempfile::tempdir().expect("a temporary folder") };
	}

	/// Adds a plugin folder with a manifest.
	pub fn add(&self, folder: &str, manifest: &str) -> PathBuf {
		let path = self.directory.path().join(folder);

		fs::create_dir_all(&path).expect("the plugin folder");
		fs::write(path.join("plugin.toml"), manifest).expect("the manifest");

		return path;
	}

	/// Adds a plugin folder with a manifest and the behavior component.
	pub fn add_with_component(&self, folder: &str, manifest: &str) {
		self.add_with(folder, manifest, behavior_component());
	}

	/// Adds a plugin folder with a manifest and `component`.
	pub fn add_with(&self, folder: &str, manifest: &str, component: &Path) {
		let path = self.add(folder, manifest);

		fs::copy(component, path.join("plugin.wasm")).expect("the component");
	}

	/// Adds a plugin folder with a manifest and `source` as its `server.js`.
	pub fn add_server(&self, folder: &str, manifest: &str, source: &str) {
		let path = self.add(folder, manifest);

		fs::write(path.join("server.js"), source).expect("the server");
	}

	pub fn path(&self) -> &Path {
		return self.directory.path();
	}

	pub fn load(&self) -> PluginHost {
		return self.load_with(PluginLimits::default());
	}

	pub fn load_with(&self, limits: PluginLimits) -> PluginHost {
		return PluginHost::load(self.directory.path(), limits, environment()).expect("the plugin host loads");
	}

	/// Loads the plugins in a host that has the runner and a log.
	pub fn load_servers(&self, limits: PluginLimits) -> PluginHost {
		let log = PluginLog::open(&self.directory.path().join(PLUGIN_LOG_FILE_NAME)).expect("the log opens");

		let options = PluginOptions::new(limits, environment())
			.with_runner(runner_component())
			.with_log(log);

		return PluginHost::load_with_defaults(&[], Some(self.directory.path()), options)
			.expect("the plugin host loads");
	}

	/// What the log of the plugins holds.
	pub fn log(&self) -> String {
		return fs::read_to_string(self.directory.path().join(PLUGIN_LOG_FILE_NAME)).expect("the log");
	}
}
