use super::support::Plugins;
use super::support::behavior_component;
use super::support::behavior_manifest;
use super::support::loaded;
use super::support::within;
use crate::plugin::CallError;
use crate::plugin::LoadError;
use crate::plugin::ManifestError;
use std::fs;

const MINIMAL_AGENT: &str = r#"
identifier = "agents"
name = "Agents"
version = "0.1.0"
host_api_version = "0.7.0"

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
		.map(|(plugin, agent)| return (plugin.manifest().identifier.as_str(), agent.identifier.as_str()))
		.collect();

	assert_eq!(agents, [("agents", "claude-code")]);
	assert!(host.failures().is_empty());
}

#[tokio::test]
async fn plugin_without_a_component_has_nothing_to_call() {
	let plugins = Plugins::new();
	plugins.add("agents", MINIMAL_AGENT);

	let host = plugins.load();

	assert!(matches!(within(loaded(&host, "agents").detect("claude-code")).await, Err(CallError::NoCode { .. })));
}

#[test]
fn host_api_version_out_of_range_does_not_load() {
	let plugins = Plugins::new();
	plugins.add("agents", &MINIMAL_AGENT.replace("host_api_version = \"0.7.0\"", "host_api_version = \"0.9.0\""));

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");
	let message = failure.error.to_string();

	assert!(matches!(failure.error, LoadError::UnsupportedHostAPI { .. }));
	assert!(message.contains("0.9.0") && message.contains("0.7.x"), "{message}");
	assert!(host.plugins().next().is_none());
	assert_eq!(host.agents().count(), 0);
}

#[tokio::test]
async fn component_that_was_built_for_the_first_version_of_the_series_works() {
	const FIRST: &[u8] = b"@0.7.0";
	const CURRENT: &[u8] = b"@0.7.3";

	let mut component = fs::read(behavior_component()).expect("the component");

	// Only the names of the interfaces have the version, and they stay as long.
	while let Some(found) = component.windows(CURRENT.len()).position(|part| return part == CURRENT) {
		component[found..found + CURRENT.len()].copy_from_slice(FIRST);
	}

	assert!(
		component.windows(FIRST.len()).any(|part| return part == FIRST),
		"the component names the version of its interfaces"
	);

	let plugins = Plugins::new();
	let manifest = behavior_manifest("behavior", "0.7.0", "\"programs\"", "\"echo\"");
	let folder = plugins.add("behavior", &manifest);
	fs::write(folder.join("plugin.wasm"), component).expect("the component");

	let host = plugins.load();

	assert!(host.failures().is_empty(), "{:?}", host.failures());

	let status = within(loaded(&host, "behavior").detect("echo"))
		.await
		.expect("the plugin answers");

	assert!(status.version.is_some_and(|path| return path.ends_with("/echo")));
}

#[test]
fn component_without_the_events_of_its_programs_does_not_load() {
	let plugins = Plugins::new();
	let interfaces = "\"programs\", \"background-programs\"";
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.1", interfaces, ""));

	let host = plugins.load();
	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(
		matches!(&failure.error, LoadError::MissingExport { interface, .. } if interface == "program-events"),
		"{failure}"
	);
}

#[test]
fn component_without_the_questions_of_its_view_does_not_load() {
	let plugins = Plugins::new();
	let view = "[[views]]\nkind = \"changes\"\nname = \"Changes\"\n";
	let manifest = behavior_manifest("behavior", "0.7.2", "\"programs\"", "") + view;
	plugins.add_with_component("behavior", &manifest);

	let host = plugins.load();
	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(
		matches!(&failure.error, LoadError::MissingExport { interface, .. } if interface == "change-events"),
		"{failure}"
	);
}

#[test]
fn component_that_says_it_knows_repositories_and_does_not_answer_does_not_load() {
	let plugins = Plugins::new();
	let manifest = behavior_manifest("behavior", "0.7.3", "\"programs\"", "")
		.replace("component = ", "exports = [\"worktree-events\"]\ncomponent = ");
	plugins.add_with_component("behavior", &manifest);

	let host = plugins.load();
	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(
		matches!(&failure.error, LoadError::MissingExport { interface, .. } if interface == "worktree-events"),
		"{failure}"
	);
}

#[test]
fn component_that_imports_an_undeclared_interface_does_not_load() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "", ""));

	let host = plugins.load();

	let failure = host.failures().first().expect("the plugin failed to load");

	assert!(matches!(&failure.error, LoadError::UndeclaredInterface { interface } if interface == "programs"));
	assert!(failure.to_string().contains("programs"));
	assert_eq!(failure.identifier.as_deref(), Some("behavior"));
}

#[test]
fn component_that_imports_a_declared_interface_loads() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", ""));

	let host = plugins.load();

	assert!(host.failures().is_empty(), "{:?}", host.failures());
	assert!(host.plugin("behavior").is_some());
}

#[tokio::test]
async fn plugin_has_no_instance_until_it_is_called() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", ""));

	let host = plugins.load();
	let plugin = host.plugin("behavior").expect("the plugin loaded");

	assert!(!within(plugin.has_instance()).await);
	assert_eq!(plugin.instantiation_count(), 0);
}

#[tokio::test]
async fn two_calls_in_a_row_use_the_same_instance() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", ""));

	let host = plugins.load();

	let first = within(loaded(&host, "behavior").detect("count")).await.expect("the first call");
	let second = within(loaded(&host, "behavior").detect("count"))
		.await
		.expect("the second call");
	let plugin = host.plugin("behavior").expect("the plugin loaded");

	assert_eq!((first.version.as_deref(), second.version.as_deref()), (Some("1"), Some("2")));
	assert!(within(plugin.has_instance()).await);
	assert_eq!(plugin.instantiation_count(), 1);
}

#[tokio::test]
async fn plugin_finds_the_programs_its_manifest_names_and_no_others() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", "\"echo\""));

	let host = plugins.load();

	let named = within(loaded(&host, "behavior").detect("echo")).await.expect("the call");
	let other = within(loaded(&host, "behavior").detect("ls")).await.expect("the call");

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
	let folder = plugins.add("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", ""));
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
