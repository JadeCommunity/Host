use super::AGENT_FILES;
use super::DEFAULT_PLUGINS;
use super::RUNNER;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::EmbeddedFile;
use jade_host::plugin::EmbeddedPlugin;
use jade_host::plugin::Manifest;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use jade_host::plugin::PluginOrigin;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// An environment that runs no shell, so that the test needs nothing from the machine.
fn environment() -> HostEnvironment {
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), BTreeMap::new());
}

#[test]
fn every_default_plugin_loads_with_no_plugin_folder() {
	let files = tempfile::tempdir().expect("a temporary folder");

	let host = PluginHost::load_with_defaults(
		DEFAULT_PLUGINS,
		None,
		PluginOptions::new(PluginLimits::default(), environment())
			.with_runner(RUNNER)
			.with_agent_files(files.path().to_path_buf()),
	)
	.expect("the plugin host loads");

	assert!(!DEFAULT_PLUGINS.is_empty());
	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert_eq!(host.plugins().count(), DEFAULT_PLUGINS.len());
	assert!(
		host.plugins()
			.all(|plugin| return matches!(plugin.origin(), PluginOrigin::Embedded(_)))
	);
}

#[test]
fn default_plugins_load_next_to_an_empty_state_directory() {
	let state = tempfile::tempdir().expect("a temporary folder");

	let host = PluginHost::load_with_defaults(
		DEFAULT_PLUGINS,
		Some(state.path()),
		PluginOptions::new(PluginLimits::default(), environment())
			.with_runner(RUNNER)
			.with_agent_files(state.path().join(AGENT_FILES)),
	)
	.expect("the plugin host loads");

	let declared: usize = DEFAULT_PLUGINS
		.iter()
		.map(|plugin| return Manifest::parse(plugin.manifest).expect("a valid manifest").agents.len())
		.sum();

	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert_eq!(host.agents().count(), declared);
}

#[tokio::test]
async fn runner_of_the_binary_runs_a_plugin_in_javascript() {
	let manifest = r#"
		identifier = "server"
		name = "Server"
		version = "0.1.0"
		host_api_version = "0.7.0"
		server = "server.js"
	"#;

	let server = b"export const agents = { detect: (agent) => (
		{ version: agent, signIn: { tag: 'signed-in' }, support: { tag: 'supported' } }
	) };";
	let options = PluginOptions::new(PluginLimits::default(), environment()).with_runner(RUNNER);

	let host = PluginHost::load_with_defaults(
		&[EmbeddedPlugin { name: "server", manifest, files: &[EmbeddedFile { path: "server.js", contents: server }] }],
		None,
		options,
	)
	.expect("the plugin host loads");

	let status = host
		.plugin("server")
		.expect("the plugin loaded")
		.detect("test")
		.await
		.expect("the plugin answers");

	assert_eq!(status.version.as_deref(), Some("test"));
}

/// An archive has the files of a plugin and nothing else, so what the build
/// embeds is what the manifest names.
#[test]
fn every_default_plugin_carries_the_files_its_manifest_names() {
	for plugin in DEFAULT_PLUGINS {
		let manifest = Manifest::parse(plugin.manifest).expect("a valid manifest");
		let of_agents = manifest.agents.iter().filter_map(|agent| return agent.icon.as_ref());
		let of_views = manifest.views.iter().filter_map(|view| return view.icon.as_ref());
		let icons = of_agents.chain(of_views).map(PathBuf::from);
		let agent_files = manifest.agents.iter().flat_map(|agent| return agent.files.iter().cloned());
		let named: BTreeSet<PathBuf> = manifest.server.iter().cloned().chain(icons).chain(agent_files).collect();
		let carried: BTreeSet<PathBuf> = plugin.files.iter().map(|file| return PathBuf::from(file.path)).collect();

		assert_eq!(carried, named, "{}", plugin.name);
		assert!(plugin.files.iter().all(|file| return !file.contents.is_empty()), "{}", plugin.name);
	}
}
