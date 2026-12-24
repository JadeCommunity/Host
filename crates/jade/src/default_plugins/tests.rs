use super::DEFAULT_PLUGINS;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::Manifest;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// An environment that runs no shell, so that the test needs nothing from the machine.
fn environment() -> HostEnvironment {
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), BTreeMap::new());
}

#[test]
fn every_default_plugin_loads_with_no_plugin_folder() {
	let host = PluginHost::load_with_defaults(
		DEFAULT_PLUGINS,
		None,
		PluginOptions::new(PluginLimits::default(), environment()),
	)
	.expect("the plugin host loads");

	assert!(!DEFAULT_PLUGINS.is_empty());
	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert_eq!(host.plugins().count(), DEFAULT_PLUGINS.len());
	assert!(host.plugins().all(|plugin| return plugin.is_approved()));
}

#[test]
fn default_plugins_load_next_to_an_empty_state_directory() {
	let state = tempfile::tempdir().expect("a temporary folder");

	let host = PluginHost::load_with_defaults(
		DEFAULT_PLUGINS,
		Some(state.path()),
		PluginOptions::new(PluginLimits::default(), environment()),
	)
	.expect("the plugin host loads");

	let declared: usize = DEFAULT_PLUGINS
		.iter()
		.map(|plugin| return Manifest::parse(plugin.manifest()).expect("a valid manifest").agents.len())
		.sum();

	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert_eq!(host.agents().count(), declared);
}

#[test]
fn every_default_plugin_carries_the_component_its_manifest_names() {
	for plugin in DEFAULT_PLUGINS {
		let manifest = Manifest::parse(plugin.manifest()).expect("a valid manifest");
		let component = manifest.component.expect("a default plugin has a component");

		let file = plugin
			.files()
			.iter()
			.find(|file| return std::path::Path::new(file.path()) == component)
			.expect("the component is in the binary");

		assert!(!file.contents().is_empty(), "{}", plugin.name());
	}
}
