use super::support::Plugins;
use super::support::behavior_component;
use super::support::behavior_manifest;
use super::support::environment;
use super::support::loaded;
use super::support::within;
use crate::plugin::EmbeddedFile;
use crate::plugin::EmbeddedPlugin;
use crate::plugin::LoadError;
use crate::plugin::ManifestError;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginOptions;
use crate::plugin::PluginOrigin;
use std::fs;

const AGENTS: &str = r#"
identifier = "agents"
name = "Agents"
version = "0.1.0"
host_api_version = "0.7.0"

[[agents]]
identifier = "claude-code"
name = "Claude Code"
program = "claude"
"#;

fn load(defaults: &[EmbeddedPlugin]) -> PluginHost {
	return PluginHost::load_with_defaults(defaults, None, PluginOptions::new(PluginLimits::default(), environment()))
		.expect("the plugin host loads");
}

#[test]
fn defaults_load_without_a_plugin_folder() {
	let host = load(&[EmbeddedPlugin { name: "agents", manifest: AGENTS, files: &[] }]);

	let agents: Vec<(&str, &str)> = host
		.agents()
		.map(|(plugin, agent)| return (plugin.manifest().identifier.as_str(), agent.identifier.as_str()))
		.collect();

	assert_eq!(agents, [("agents", "claude-code")]);
	assert!(host.failures().is_empty());
}

#[test]
fn defaults_load_next_to_an_empty_plugin_folder() {
	let plugins = Plugins::new();

	let host = PluginHost::load_with_defaults(
		&[EmbeddedPlugin { name: "agents", manifest: AGENTS, files: &[] }],
		Some(plugins.path()),
		PluginOptions::new(PluginLimits::default(), environment()),
	)
	.expect("the plugin host loads");

	assert_eq!(host.agents().count(), 1);
	assert!(host.failures().is_empty());
}

#[test]
fn plugin_says_whether_the_host_carries_it_or_a_folder_has_it() {
	let plugins = Plugins::new();
	let path = plugins.add("other", &AGENTS.replace("\"agents\"", "\"other\""));

	let host = PluginHost::load_with_defaults(
		&[EmbeddedPlugin { name: "agents", manifest: AGENTS, files: &[] }],
		Some(plugins.path()),
		PluginOptions::new(PluginLimits::default(), environment()),
	)
	.expect("the plugin host loads");

	let default = host.plugin("agents").expect("the default plugin loaded");
	let folder = host.plugin("other").expect("the folder plugin loaded");

	assert_eq!(default.origin(), &PluginOrigin::Embedded("agents".to_owned()));
	assert_eq!(folder.origin(), &PluginOrigin::Folder(path));
}

#[test]
fn default_plugin_with_an_unsupported_host_api_does_not_load() {
	let manifest = AGENTS.replace("host_api_version = \"0.7.0\"", "host_api_version = \"0.9.0\"");

	let host = load(&[EmbeddedPlugin { name: "agents", manifest: &manifest, files: &[] }]);

	let failure = host.failures().first().expect("the plugin failed to load");
	let message = failure.error.to_string();

	assert!(matches!(failure.error, LoadError::UnsupportedHostAPI { .. }));
	assert!(message.contains("0.9.0") && message.contains("0.7.x"), "{message}");
	assert_eq!(failure.origin, PluginOrigin::Embedded("agents".to_owned()));
	assert!(host.plugins().next().is_none());
}

#[test]
fn default_plugin_with_a_manifest_that_is_not_valid_is_reported_by_name() {
	let host = load(&[EmbeddedPlugin { name: "broken", manifest: "identifier = 1", files: &[] }]);

	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(matches!(failure.error, LoadError::Manifest(ManifestError::Parse { .. })));
	assert!(failure.to_string().starts_with("default plugin broken: "), "{failure}");
}

#[test]
fn default_plugin_whose_component_is_not_in_the_binary_does_not_load() {
	let manifest = behavior_manifest("behavior", "0.7.0", "\"programs\"", "");

	let host = load(&[EmbeddedPlugin { name: "behavior", manifest: &manifest, files: &[] }]);

	assert!(matches!(
		host.failures().first().map(|failure| return &failure.error),
		Some(LoadError::ReadComponent { .. })
	));
}

#[test]
fn default_plugin_goes_through_the_checks_on_its_component() {
	let manifest = behavior_manifest("behavior", "0.7.0", "", "");
	let component = fs::read(behavior_component()).expect("the component");
	let files = [EmbeddedFile { path: "plugin.wasm", contents: &component }];

	let host = load(&[EmbeddedPlugin { name: "behavior", manifest: &manifest, files: &files }]);

	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(matches!(&failure.error, LoadError::UndeclaredInterface { interface } if interface == "programs"));
}

#[tokio::test]
async fn default_plugin_runs_its_component_from_memory() {
	let manifest = behavior_manifest("behavior", "0.7.0", "\"programs\"", "\"echo\"");
	let component = fs::read(behavior_component()).expect("the component");
	let files = [EmbeddedFile { path: "plugin.wasm", contents: &component }];

	let host = load(&[EmbeddedPlugin { name: "behavior", manifest: &manifest, files: &files }]);

	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert!(within(loaded(&host, "behavior").detect("count")).await.is_ok());
}

#[test]
fn folder_plugin_cannot_take_the_identifier_of_a_default_plugin() {
	let plugins = Plugins::new();
	plugins.add("copy", AGENTS);

	let host = PluginHost::load_with_defaults(
		&[EmbeddedPlugin { name: "agents", manifest: AGENTS, files: &[] }],
		Some(plugins.path()),
		PluginOptions::new(PluginLimits::default(), environment()),
	)
	.expect("the plugin host loads");

	let failure = host.failures().first().expect("the folder plugin failed to load");

	assert!(matches!(
		&failure.error,
		LoadError::DuplicateIdentifier { origin: PluginOrigin::Embedded(name), .. } if name == "agents"
	));

	assert!(matches!(failure.origin, PluginOrigin::Folder(_)));
	assert!(
		host.plugin("agents")
			.is_some_and(|plugin| return matches!(plugin.origin(), PluginOrigin::Embedded(_)))
	);
}
