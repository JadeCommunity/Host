use super::support::Plugins;
use super::support::behavior_manifest;
use super::support::within;
use crate::plugin::CallError;
use crate::plugin::LoadError;
use crate::plugin::ManifestError;

const MINIMAL_AGENT: &str = r#"
identifier = "agents"
name = "Agents"
version = "0.1.0"
host_api_version = "0.6.0"

[[agents]]
identifier = "claude-code"
name = "Claude Code"
program = "claude"
"#;

#[test]
fn plugin_without_a_component_lists_its_agent() {
	let plugins = Plugins::new();
	plugins.add("agents", MINIMAL_AGENT);

	let host = plugins.load();

	let agents: Vec<(&str, &str)> = host
		.agents()
		.map(|(plugin, agent)| return (plugin, agent.identifier.as_str()))
		.collect();

	assert_eq!(agents, [("agents", "claude-code")]);
	assert!(host.failures().is_empty());
}

#[tokio::test]
async fn plugin_without_a_component_has_nothing_to_call() {
	let plugins = Plugins::new();
	plugins.add("agents", MINIMAL_AGENT);

	let host = plugins.load();

	assert!(matches!(within(host.detect("agents", "claude-code")).await, Err(CallError::NoComponent { .. })));
}

#[tokio::test]
async fn call_to_an_unknown_plugin_is_an_error() {
	let host = Plugins::new().load();

	assert!(matches!(within(host.detect("missing", "agent")).await, Err(CallError::UnknownPlugin { .. })));
}

#[test]
fn host_api_version_out_of_range_does_not_load() {
	let plugins = Plugins::new();
	plugins.add("agents", &MINIMAL_AGENT.replace("host_api_version = \"0.6.0\"", "host_api_version = \"0.9.0\""));

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");
	let message = failure.error.to_string();

	assert!(matches!(failure.error, LoadError::UnsupportedHostAPI { .. }));
	assert!(message.contains("0.9.0") && message.contains("0.6.x"), "{message}");
	assert!(host.plugins().next().is_none());
	assert_eq!(host.agents().count(), 0);
}

#[test]
fn component_that_imports_an_undeclared_interface_does_not_load() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "", ""));

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(matches!(&failure.error, LoadError::UndeclaredInterface { interface } if interface == "programs"));
	assert!(failure.to_string().contains("programs"));
	assert_eq!(failure.identifier.as_deref(), Some("behavior"));
}

#[test]
fn component_that_imports_a_declared_interface_loads() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));

	let host = plugins.load();

	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert!(host.plugin("behavior").is_some());
}

#[tokio::test]
async fn plugin_has_no_instance_until_it_is_called() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));

	let host = plugins.load();
	let plugin = host.plugin("behavior").expect("the plugin loaded");

	assert!(!within(plugin.has_instance()).await);
	assert_eq!(plugin.instantiation_count(), 0);
}

#[tokio::test]
async fn two_calls_in_a_row_use_the_same_instance() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));

	let host = plugins.load();

	let first = within(host.detect("behavior", "count")).await.expect("the first call");
	let second = within(host.detect("behavior", "count")).await.expect("the second call");
	let plugin = host.plugin("behavior").expect("the plugin loaded");

	assert_eq!((first.version.as_deref(), second.version.as_deref()), (Some("1"), Some("2")));
	assert!(within(plugin.has_instance()).await);
	assert_eq!(plugin.instantiation_count(), 1);
}

#[tokio::test]
async fn plugin_finds_the_programs_its_manifest_names_and_no_others() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", "\"echo\""));

	let host = plugins.load();

	let named = within(host.detect("behavior", "echo")).await.expect("the call");
	let other = within(host.detect("behavior", "ls")).await.expect("the call");

	assert!(named.version.is_some_and(|path| return path.ends_with("/echo")));
	assert_eq!(other.version, None);
}

#[test]
fn manifest_that_is_not_valid_is_reported_with_its_folder() {
	let plugins = Plugins::new();
	let folder = plugins.add("broken", "identifier = 1");

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");

	assert_eq!(failure.origin, crate::plugin::PluginOrigin::Folder(folder));
	assert_eq!(failure.identifier, None);
	assert!(matches!(failure.error, LoadError::Manifest(ManifestError::Parse { .. })));
}

#[test]
fn folder_without_a_manifest_is_reported() {
	let plugins = Plugins::new();
	std::fs::remove_file(plugins.add("empty", "").join("plugin.toml")).expect("removing the manifest");

	let host = plugins.load();

	assert!(matches!(
		host.failures().first().map(|failure| return &failure.error),
		Some(LoadError::Manifest(ManifestError::Read { .. }))
	));
}

#[test]
fn second_plugin_with_the_same_identifier_does_not_load() {
	let plugins = Plugins::new();
	plugins.add("a", MINIMAL_AGENT);
	plugins.add("b", MINIMAL_AGENT);

	let host = plugins.load();

	assert_eq!(host.plugins().count(), 1);
	assert!(matches!(
		host.failures().first().map(|failure| return &failure.error),
		Some(LoadError::DuplicateIdentifier { .. })
	));
}

#[test]
fn component_that_is_not_a_component_does_not_load() {
	let plugins = Plugins::new();
	let folder = plugins.add("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));
	std::fs::write(folder.join("plugin.wasm"), b"not wasm").expect("writing the file");

	let host = plugins.load();

	assert!(matches!(
		host.failures().first().map(|failure| return &failure.error),
		Some(LoadError::CompileComponent { .. })
	));
}

#[test]
fn missing_plugin_folder_is_an_error_of_the_host() {
	let result = crate::plugin::PluginHost::load(
		std::path::Path::new("/nonexistent/plugins"),
		crate::plugin::PluginLimits::default(),
		super::support::environment(),
	);

	assert!(matches!(result, Err(crate::plugin::PluginHostError::ReadDirectory { .. })));
}
