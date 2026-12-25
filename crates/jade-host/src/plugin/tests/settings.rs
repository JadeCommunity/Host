use super::support::Plugins;
use super::support::behavior_manifest;
use super::support::environment;
use super::support::loaded;
use super::support::within;
use crate::configuration::Configuration;
use crate::plugin::AgentLaunch;
use crate::plugin::AgentProgram;
use crate::plugin::Availability;
use crate::plugin::Manifest;
use crate::plugin::PluginHost;
use crate::plugin::PluginSettings;
use crate::plugin::ProgramAccess;
use crate::plugin::SettingKind;
use crate::plugin::SettingValue;
use crate::plugin::SettingsProblem;
use crate::plugin::bindings::jade::host::programs::Host;
use crate::plugin::bindings::jade::host::programs::Limits;
use jade_protocol::SettingSource;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

const HEADER: &str =
	"identifier = \"my-plugin\"\nname = \"My plugin\"\nversion = \"0.1.0\"\nhost_api_version = \"0.7.0\"\n";

const VERBOSE: &str = r#"
[[settings]]
key = "verbose"
title = "Verbose"
description = "Print more."
type = "boolean"
default = false
"#;

const LIMIT: &str = r#"
[[settings]]
key = "limit"
title = "Limit"
type = "integer"
default = 5
minimum = 1
maximum = 10
"#;

const AGENT: &str = r#"
[[agents]]
identifier = "claude-code"
name = "Claude Code"
program = "claude"
arguments = ["--acp"]
environment = { LEVEL = "1", KEPT = "yes" }
"#;

/// An agent whose program is `sh`, for the behavior component.
const SHELL_AGENT: &str = r#"
interfaces = ["programs"]
programs = ["printenv"]
component = "plugin.wasm"

[[agents]]
identifier = "shell"
name = "Shell"
program = "sh"
"#;

fn manifest(body: &str) -> Manifest {
	return Manifest::parse(&format!("{HEADER}{body}")).expect("a valid manifest");
}

fn manifest_error(body: &str) -> String {
	return Manifest::parse(&format!("{HEADER}{body}"))
		.expect_err("an invalid manifest")
		.to_string();
}

fn resolve(body: &str, file: &str) -> PluginSettings {
	let configuration = Configuration::parse(file).expect("a valid configuration");

	return PluginSettings::resolve(&manifest(body), configuration.plugins.get("my-plugin"), None);
}

fn launch(body: &str, file: &str) -> AgentLaunch {
	let manifest = manifest(body);
	let configuration = Configuration::parse(file).expect("a valid configuration");
	let settings = PluginSettings::resolve(&manifest, configuration.plugins.get("my-plugin"), None);

	return AgentLaunch::new(&manifest.agents[0], &settings.standard(), &[], &BTreeMap::new());
}

/// Resolves the settings of `body` with `file` and with `profile`, the TOML of
/// the values that the profile keeps.
fn resolve_with_profile(body: &str, file: &str, profile: &str) -> PluginSettings {
	let configuration = Configuration::parse(file).expect("a valid configuration");
	let profile: BTreeMap<String, toml::Value> = toml::from_str(profile).expect("valid values");

	return PluginSettings::resolve(&manifest(body), configuration.plugins.get("my-plugin"), Some(&profile));
}

/// The value of the setting `key`.
fn value<'settings>(settings: &'settings PluginSettings, key: &str) -> Option<&'settings SettingValue> {
	return settings.entry(key).map(|entry| return &entry.value);
}

fn keys_and_sources(settings: &PluginSettings) -> Vec<(&str, SettingSource)> {
	return settings
		.all()
		.iter()
		.map(|entry| return (entry.setting.key.as_str(), entry.source.clone()))
		.collect();
}

fn limits() -> Limits {
	return Limits { timeout_milliseconds: 5000, output_bytes: 1024 };
}

#[test]
fn manifest_reads_every_kind_of_setting() {
	let manifest = manifest(
		r#"
[[settings]]
key = "name"
title = "Name"
type = "text"
default = "one"

[[settings]]
key = "mode"
title = "Mode"
type = "text"
default = "fast"
choices = [{ value = "fast", label = "Fast" }, { value = "safe", label = "Safe" }]

[[settings]]
key = "ratio"
title = "Ratio"
type = "number"
default = 1
minimum = 0.5
maximum = 2.5

[[settings]]
key = "limit"
title = "Limit"
type = "integer"
default = 3
minimum = 1

[[settings]]
key = "verbose"
title = "Verbose"
description = "Print more."
type = "boolean"
default = true
"#,
	);

	let kinds: Vec<&str> = manifest.settings.iter().map(|setting| return setting.kind.name()).collect();

	assert_eq!(kinds, ["text", "text", "number", "integer", "boolean"]);
	assert!(matches!(&manifest.settings[1].kind, SettingKind::Text { choices } if choices.len() == 2));
	assert_eq!(manifest.settings[2].default, SettingValue::Number(1.0));
	assert_eq!(manifest.settings[2].kind, SettingKind::Number { minimum: Some(0.5), maximum: Some(2.5) });
	assert_eq!(manifest.settings[3].kind, SettingKind::Integer { minimum: Some(1), maximum: None });
	assert_eq!(manifest.settings[4].description, "Print more.");
	assert_eq!(manifest.settings[0].description, "");
}

#[test]
fn manifest_without_settings_has_none() {
	assert_eq!(manifest("").settings, []);
}

#[test]
fn manifest_refuses_two_settings_with_one_key() {
	let error = manifest_error(&format!("{VERBOSE}{VERBOSE}"));

	assert!(error.contains("settings[1].key") && error.contains("verbose"), "{error}");
}

#[test]
fn manifest_refuses_a_default_of_the_wrong_type() {
	let error = manifest_error(&VERBOSE.replace("false", "\"no\""));

	assert!(error.contains("verbose") && error.contains("default") && error.contains("boolean"), "{error}");
}

#[test]
fn manifest_refuses_a_default_outside_the_limits() {
	let error = manifest_error(&LIMIT.replace("default = 5", "default = 50"));

	assert!(error.contains("limit") && error.contains("above the maximum 10"), "{error}");
}

#[test]
fn manifest_refuses_a_default_that_is_not_a_choice() {
	let error = manifest_error(
		r#"
[[settings]]
key = "mode"
title = "Mode"
type = "text"
default = "slow"
choices = [{ value = "fast", label = "Fast" }]
"#,
	);

	assert!(error.contains("mode") && error.contains("slow"), "{error}");
}

#[test]
fn manifest_refuses_a_reserved_key_and_names_it() {
	for key in ["program", "arguments", "environment"] {
		let error = manifest_error(&VERBOSE.replace("verbose", key));

		assert!(error.contains(&format!("the key {key} is reserved")), "{error}");
	}
}

#[test]
fn manifest_refuses_limits_on_a_boolean() {
	let error = manifest_error(&format!("{VERBOSE}minimum = 1\n"));

	assert!(error.contains("verbose") && error.contains("minimum"), "{error}");
}

#[test]
fn manifest_refuses_a_minimum_above_the_maximum() {
	let error = manifest_error(&LIMIT.replace("minimum = 1", "minimum = 20"));

	assert!(error.contains("above the maximum"), "{error}");
}

#[test]
fn manifest_refuses_a_fractional_limit_on_an_integer() {
	let error = manifest_error(&LIMIT.replace("maximum = 10", "maximum = 9.5"));

	assert!(error.contains("integer"), "{error}");
}

#[test]
fn manifest_refuses_an_unknown_type() {
	let error = manifest_error(&VERBOSE.replace("boolean", "colour"));

	assert!(error.contains("colour"), "{error}");
}

#[test]
fn manifest_refuses_a_key_with_a_space() {
	let error = manifest_error(&VERBOSE.replace("\"verbose\"", "\"very verbose\""));

	assert!(error.contains("very verbose"), "{error}");
}

#[test]
fn setting_is_its_default_when_the_file_says_nothing() {
	let settings = resolve(VERBOSE, "");

	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(false)));
	assert_eq!(settings.problems(), []);
}

#[test]
fn setting_takes_the_value_from_the_file() {
	let settings = resolve(VERBOSE, "[plugins.my-plugin.settings]\nverbose = true\n");

	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(true)));
	assert_eq!(settings.problems(), []);
}

#[test]
fn settings_come_in_the_order_of_the_manifest_with_their_values() {
	let settings = resolve(&format!("{LIMIT}{VERBOSE}"), "[plugins.my-plugin.settings]\nlimit = 7\n");

	let pairs: Vec<(&str, &SettingValue)> = settings
		.iter()
		.map(|(setting, value)| return (setting.key.as_str(), value))
		.collect();

	assert_eq!(pairs, [("limit", &SettingValue::Integer(7)), ("verbose", &SettingValue::Boolean(false))]);
}

#[test]
fn setting_of_the_wrong_type_takes_its_default_and_names_the_plugin_and_the_key() {
	let settings = resolve(VERBOSE, "[plugins.my-plugin.settings]\nverbose = \"yes\"\n");

	let message = settings.problems()[0].to_string();

	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(false)));
	assert_eq!(settings.problems().len(), 1);

	assert!(
		matches!(&settings.problems()[0], SettingsProblem::InvalidValue { plugin, key, .. } if plugin == "my-plugin" && key == "verbose")
	);

	assert!(message.contains("my-plugin") && message.contains("verbose"), "{message}");
}

#[test]
fn integer_out_of_range_takes_its_default_and_reports_a_problem() {
	let settings = resolve(LIMIT, "[plugins.my-plugin.settings]\nlimit = 50\n");

	assert_eq!(value(&settings, "limit"), Some(&SettingValue::Integer(5)));
	assert!(matches!(&settings.problems()[0], SettingsProblem::InvalidValue { key, .. } if key == "limit"));
}

#[test]
fn integer_setting_refuses_a_float_and_number_setting_takes_an_integer() {
	let float = resolve(LIMIT, "[plugins.my-plugin.settings]\nlimit = 2.5\n");
	let number = resolve(
		"[[settings]]\nkey = \"ratio\"\ntitle = \"Ratio\"\ntype = \"number\"\ndefault = 1.5\n",
		"[plugins.my-plugin.settings]\nratio = 2\n",
	);

	assert_eq!(value(&float, "limit"), Some(&SettingValue::Integer(5)));
	assert_eq!(float.problems().len(), 1);
	assert_eq!(value(&number, "ratio"), Some(&SettingValue::Number(2.0)));
	assert_eq!(number.problems(), []);
}

#[test]
fn choice_outside_the_list_takes_its_default() {
	let body = r#"
[[settings]]
key = "mode"
title = "Mode"
type = "text"
default = "fast"
choices = [{ value = "fast", label = "Fast" }, { value = "safe", label = "Safe" }]
"#;

	let valid = resolve(body, "[plugins.my-plugin.settings]\nmode = \"safe\"\n");
	let invalid = resolve(body, "[plugins.my-plugin.settings]\nmode = \"slow\"\n");

	assert_eq!(value(&valid, "mode"), Some(&SettingValue::Text("safe".to_owned())));
	assert_eq!(value(&invalid, "mode"), Some(&SettingValue::Text("fast".to_owned())));
	assert_eq!(invalid.problems().len(), 1);
}

#[test]
fn key_that_the_plugin_does_not_declare_is_a_problem_that_names_the_key() {
	let settings = resolve(VERBOSE, "[plugins.my-plugin.settings]\nverbos = true\n");

	let message = settings.problems()[0].to_string();

	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(false)));
	assert!(matches!(&settings.problems()[0], SettingsProblem::UnknownSetting { key, .. } if key == "verbos"));
	assert!(message.contains("verbos"), "{message}");
}

#[test]
fn standard_key_of_a_plugin_without_an_agent_is_an_unknown_key() {
	let settings = resolve(VERBOSE, "[plugins.my-plugin.settings]\nprogram = \"/bin/sh\"\n");

	assert!(matches!(&settings.problems()[0], SettingsProblem::UnknownSetting { key, .. } if key == "program"));
	assert!(settings.standard().program.is_none());
}

#[test]
fn standard_key_of_a_plugin_with_two_agents_is_a_problem_and_changes_nothing() {
	let second = AGENT.replace("claude-code", "other").replace("\"claude\"", "\"other\"");
	let settings = resolve(&format!("{AGENT}{second}"), "[plugins.my-plugin.settings]\nprogram = \"/bin/sh\"\n");

	assert!(
		matches!(&settings.problems()[0], SettingsProblem::AmbiguousAgent { key, agents: 2, .. } if key == "program")
	);

	assert!(settings.standard().program.is_none());
}

#[test]
fn standard_settings_that_are_not_valid_are_problems_and_change_nothing() {
	let file = "[plugins.my-plugin.settings]\nprogram = 3\narguments = [1]\nenvironment = { LEVEL = 2 }\n";
	let settings = resolve(AGENT, file);

	let keys: Vec<&str> = settings
		.problems()
		.iter()
		.filter_map(|problem| match problem {
			SettingsProblem::InvalidValue { key, .. } => Some(key.as_str()),
			_ => None,
		})
		.collect();

	assert_eq!(keys, ["program", "arguments", "environment"]);
	assert_eq!(settings.standard(), crate::plugin::StandardSettings::default());
}

#[test]
fn standard_settings_follow_the_declared_ones_with_their_defaults() {
	let settings = resolve(&format!("{VERBOSE}{AGENT}"), "");

	assert_eq!(
		keys_and_sources(&settings),
		[
			("verbose", SettingSource::Default),
			("program", SettingSource::Default),
			("arguments", SettingSource::Default),
			("environment", SettingSource::Default),
		]
	);

	assert_eq!(value(&settings, "program"), Some(&SettingValue::Text("claude".to_owned())));
	assert_eq!(value(&settings, "arguments"), Some(&SettingValue::Arguments(Vec::new())));
}

#[test]
fn value_from_the_file_has_the_file_as_its_source() {
	let settings = resolve(
		&format!("{VERBOSE}{AGENT}"),
		"[plugins.my-plugin.settings]\nverbose = true\narguments = [\"--fast\"]\n",
	);

	assert_eq!(
		keys_and_sources(&settings),
		[
			("verbose", SettingSource::File),
			("program", SettingSource::Default),
			("arguments", SettingSource::File),
			("environment", SettingSource::Default),
		]
	);

	assert_eq!(value(&settings, "arguments"), Some(&SettingValue::Arguments(vec!["--fast".to_owned()])));
}

#[test]
fn value_from_the_file_that_is_not_valid_keeps_the_file_as_its_source_with_the_default() {
	let settings = resolve(VERBOSE, "[plugins.my-plugin.settings]\nverbose = \"yes\"\n");

	assert_eq!(keys_and_sources(&settings), [("verbose", SettingSource::File)]);
	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(false)));
}

#[test]
fn value_that_the_profile_keeps_has_the_profile_as_its_source() {
	let settings = resolve_with_profile(&format!("{VERBOSE}{AGENT}"), "", "verbose = true\nprogram = \"/bin/sh\"\n");

	assert_eq!(
		keys_and_sources(&settings),
		[
			("verbose", SettingSource::Profile),
			("program", SettingSource::Profile),
			("arguments", SettingSource::Default),
			("environment", SettingSource::Default),
		]
	);

	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(true)));
	assert_eq!(settings.standard().program.as_deref(), Some("/bin/sh"));
	assert_eq!(settings.problems(), []);
}

#[test]
fn value_from_the_file_wins_over_the_one_that_the_profile_keeps() {
	let settings = resolve_with_profile(VERBOSE, "[plugins.my-plugin.settings]\nverbose = false\n", "verbose = true\n");

	assert_eq!(keys_and_sources(&settings), [("verbose", SettingSource::File)]);
	assert_eq!(value(&settings, "verbose"), Some(&SettingValue::Boolean(false)));
}

#[test]
fn value_that_the_profile_keeps_and_that_is_no_longer_valid_takes_the_default_and_is_a_problem() {
	let settings = resolve_with_profile(LIMIT, "", "limit = 50\n");

	let message = settings.problems()[0].to_string();

	assert_eq!(keys_and_sources(&settings), [("limit", SettingSource::Profile)]);
	assert_eq!(value(&settings, "limit"), Some(&SettingValue::Integer(5)));
	assert!(
		matches!(&settings.problems()[0], SettingsProblem::InvalidStoredValue { plugin, key, .. } if plugin == "my-plugin" && key == "limit")
	);

	assert!(message.contains("the profile keeps") && message.contains("above the maximum 10"), "{message}");
}

#[test]
fn value_that_the_profile_keeps_for_a_key_the_plugin_does_not_have_is_left_alone() {
	let settings = resolve_with_profile(VERBOSE, "", "removed = 3\n");

	assert_eq!(keys_and_sources(&settings), [("verbose", SettingSource::Default)]);
	assert_eq!(settings.problems(), []);
}

#[test]
fn plugin_without_exactly_one_agent_has_no_standard_settings() {
	let second = AGENT.replace("claude-code", "other").replace("\"claude\"", "\"other\"");

	for body in [VERBOSE.to_owned(), format!("{VERBOSE}{AGENT}{second}")] {
		assert_eq!(keys_and_sources(&resolve(&body, "")), [("verbose", SettingSource::Default)]);
	}
}

#[test]
fn plugin_gets_only_the_settings_it_declares() {
	let settings = resolve(&format!("{VERBOSE}{AGENT}"), "[plugins.my-plugin.settings]\nprogram = \"/bin/sh\"\n");

	let keys: Vec<&str> = settings.iter().map(|(setting, _)| return setting.key.as_str()).collect();

	assert_eq!(keys, ["verbose"]);
}

#[test]
fn another_program_replaces_the_program_and_keeps_the_arguments_of_the_plugin() {
	let launch = launch(AGENT, "[plugins.my-plugin.settings]\nprogram = \"/opt/claude/bin/claude\"\n");

	assert_eq!(launch.program, "/opt/claude/bin/claude");
	assert_eq!(launch.arguments, ["--acp"]);
}

#[test]
fn without_settings_the_agent_starts_as_the_manifest_says() {
	let launch = launch(AGENT, "");

	assert_eq!(launch.program, "claude");
	assert_eq!(launch.arguments, ["--acp"]);
	assert_eq!(launch.environment.len(), 2);
}

#[test]
fn more_arguments_come_after_the_ones_of_the_plugin() {
	let launch = launch(AGENT, "[plugins.my-plugin.settings]\narguments = [\"--verbose\"]\n");

	assert_eq!(launch.arguments, ["--acp", "--verbose"]);
	assert_eq!(launch.program, "claude");
}

#[test]
fn variables_of_the_person_win_over_the_ones_of_the_manifest() {
	let launch = launch(AGENT, "[plugins.my-plugin.settings]\nenvironment = { LEVEL = \"9\", EXTRA = \"1\" }\n");

	let pairs: Vec<(&str, &str)> = launch
		.environment
		.iter()
		.map(|(name, value)| return (name.as_str(), value.as_str()))
		.collect();

	assert_eq!(pairs, [("EXTRA", "1"), ("KEPT", "yes"), ("LEVEL", "9")]);
}

#[test]
fn variables_set_for_one_plugin_do_not_reach_the_agent_of_another() {
	let pi = AGENT.replace("claude-code", "pi").replace("\"claude\"", "\"pi\"");

	let plugins = Plugins::new();
	plugins.add("claude-code", &format!("{}{AGENT}", HEADER.replace("my-plugin", "claude-code")));
	plugins.add("pi", &format!("{}{pi}", HEADER.replace("my-plugin", "pi")));

	let mut host = plugins.load();
	let configuration = Configuration::parse("[plugins.claude-code.settings]\nenvironment = { SECRET = \"1\" }\n")
		.expect("a valid file");

	host.configure(&configuration, &BTreeMap::new());

	let claude = host
		.plugin("claude-code")
		.and_then(|plugin| return plugin.launch("claude-code"))
		.expect("an agent");

	let pi = host
		.plugin("pi")
		.and_then(|plugin| return plugin.launch("pi"))
		.expect("an agent");

	assert!(claude.environment.contains_key("SECRET"));
	assert!(!pi.environment.contains_key("SECRET"));
	assert_eq!(host.settings_problems(), []);
}

#[test]
fn program_that_is_not_there_is_missing_and_the_path_is_what_was_searched() {
	let launch = launch(AGENT, "[plugins.my-plugin.settings]\nprogram = \"/jade-no-such-folder/claude\"\n");

	assert_eq!(
		launch.availability(&environment()),
		Availability::Missing { searched: vec![PathBuf::from("/jade-no-such-folder/claude")] }
	);
}

#[test]
fn program_that_is_a_name_searches_the_folders_of_the_path() {
	let launch = launch(AGENT.replace("\"claude\"", "\"jade-no-such-program\"").as_str(), "");

	let environment = environment();
	let Availability::Missing { searched } = launch.availability(&environment) else {
		panic!("the program does not exist");
	};

	assert_eq!(searched, environment.search_path());
	assert_ne!(searched, Vec::<PathBuf>::new());
}

#[test]
fn program_that_is_there_is_found() {
	let launch = launch(AGENT, "[plugins.my-plugin.settings]\nprogram = \"/bin/sh\"\n");

	assert_eq!(launch.availability(&environment()), Availability::Found(PathBuf::from("/bin/sh")));
}

#[test]
fn host_reports_settings_for_a_plugin_that_is_not_loaded_and_keeps_running() {
	let plugins = Plugins::new();
	plugins.add("my-plugin", &format!("{HEADER}{VERBOSE}"));

	let mut host = plugins.load();
	let configuration = Configuration::parse(
		"[plugins.gone.settings]\nverbose = true\n\n[plugins.my-plugin.settings]\nverbose = true\n",
	)
	.expect("a valid file");

	host.configure(&configuration, &BTreeMap::new());

	let message = host.settings_problems()[0].to_string();

	assert_eq!(host.settings_problems().len(), 1);
	assert!(matches!(&host.settings_problems()[0], SettingsProblem::UnknownPlugin { plugin } if plugin == "gone"));
	assert!(message.contains("gone"), "{message}");
	assert_eq!(
		host.plugin("my-plugin")
			.and_then(|plugin| return value(&plugin.settings(), "verbose").cloned()),
		Some(SettingValue::Boolean(true))
	);
}

#[test]
fn host_reports_a_value_that_the_profile_keeps_and_that_is_not_valid() {
	let plugins = Plugins::new();
	plugins.add("my-plugin", &format!("{HEADER}{LIMIT}"));

	let mut host = plugins.load();
	let stored =
		BTreeMap::from([("my-plugin".to_owned(), BTreeMap::from([("limit".to_owned(), toml::Value::Integer(50))]))]);

	host.configure(&Configuration::default(), &stored);

	assert!(
		matches!(host.settings_problems(), [SettingsProblem::InvalidStoredValue { key, .. }] if key == "limit"),
		"{:?}",
		host.settings_problems()
	);
}

#[test]
fn host_collects_the_problems_of_every_plugin() {
	let plugins = Plugins::new();
	plugins.add("my-plugin", &format!("{HEADER}{VERBOSE}"));

	let mut host = plugins.load();
	let configuration =
		Configuration::parse("[plugins.my-plugin.settings]\nverbose = 1\nother = 2\n").expect("a valid file");

	host.configure(&configuration, &BTreeMap::new());

	assert_eq!(host.settings_problems().len(), 2);

	host.configure(&Configuration::default(), &BTreeMap::new());

	assert_eq!(host.settings_problems(), []);
}

/// An agent whose program the manifest names `jade-no-such-program`, changed
/// to `echo`.
fn echo_agent() -> AgentProgram {
	return AgentProgram {
		name: "jade-no-such-program".to_owned(),
		program: "echo".to_owned(),
		environment: BTreeMap::new(),
	};
}

#[tokio::test]
async fn program_access_runs_the_changed_program_under_the_name_of_the_manifest() {
	let mut access = ProgramAccess::new(["jade-no-such-program"], Arc::new(environment()));
	access.set_agent(Some(echo_agent()));

	let output = within(access.run("jade-no-such-program".to_owned(), vec!["changed".to_owned()], limits()))
		.await
		.expect("the changed program runs");

	assert_eq!(output.standard_output, "changed\n");
}

#[tokio::test]
async fn program_access_does_not_give_the_name_of_the_changed_program_to_the_plugin() {
	let mut access = ProgramAccess::new(["jade-no-such-program"], Arc::new(environment()));
	access.set_agent(Some(echo_agent()));

	assert_eq!(within(access.find("echo".to_owned())).await, None);
}

#[tokio::test]
async fn changed_program_reaches_the_next_detection_of_the_same_instance() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.7.0", "\"programs\"", ""));

	let host = plugins.load();
	let plugin = host.plugin("behavior").expect("the plugin loaded");
	let configuration =
		Configuration::parse("[plugins.behavior.settings]\nprogram = \"/bin/sh\"\n").expect("a valid file");

	let before = within(plugin.detect("counter")).await.expect("the call works");

	plugin.set_settings(PluginSettings::resolve(plugin.manifest(), configuration.plugins.get("behavior"), None));
	let changed = within(plugin.detect("counter")).await.expect("the call works");

	plugin.set_settings(PluginSettings::defaults(plugin.manifest()));
	let reset = within(plugin.detect("counter")).await.expect("the call works");

	assert_eq!(before.version, None);
	assert_eq!(changed.version.as_deref(), Some("/bin/sh"));
	assert_eq!(reset.version, None);
	assert_eq!(plugin.instantiation_count(), 1);
}

/// The plugin `my-plugin` with the behavior component and an agent whose
/// program is `sh`, set up with the configuration file `file`.
fn shell_agent_host(file: &str) -> (Plugins, PluginHost) {
	let plugins = Plugins::new();
	plugins.add_with_component("my-plugin", &format!("{HEADER}{SHELL_AGENT}"));

	let mut host = plugins.load();
	let configuration = Configuration::parse(file).expect("a valid file");
	host.configure(&configuration, &BTreeMap::new());

	return (plugins, host);
}

#[tokio::test]
async fn detection_runs_the_program_of_the_agent_with_the_variables_of_the_person() {
	let (_plugins, host) =
		shell_agent_host("[plugins.my-plugin.settings]\nenvironment = { JADE_DETECTION = \"seen\" }\n");

	// The behavior component runs `sh -c <script>` and gives its exit code as the version.
	let status = within(loaded(&host, "my-plugin").detect("run\nsh\n-c\ntest \"$JADE_DETECTION\" = seen"))
		.await
		.expect("the call works");

	assert_eq!(status.version.as_deref(), Some("0"), "the detection run did not see JADE_DETECTION");
}

#[tokio::test]
async fn detection_gives_the_variables_of_the_agent_to_its_program_only() {
	let (_plugins, host) =
		shell_agent_host("[plugins.my-plugin.settings]\nenvironment = { JADE_DETECTION = \"seen\" }\n");

	let status = within(loaded(&host, "my-plugin").detect("run\nprintenv\nJADE_DETECTION"))
		.await
		.expect("the call works");

	assert_eq!(status.version.as_deref(), Some("1"), "printenv saw JADE_DETECTION");
}

#[tokio::test]
async fn detection_runs_the_program_of_the_agent_without_the_arguments_of_the_person() {
	let (_plugins, host) = shell_agent_host("[plugins.my-plugin.settings]\narguments = [\"--model\", \"small\"]\n");

	// `sh -c 'exit $#' sh` exits with the number of arguments that follow its own.
	let status = within(loaded(&host, "my-plugin").detect("run\nsh\n-c\nexit $#\nsh"))
		.await
		.expect("the call works");

	assert_eq!(status.version.as_deref(), Some("0"), "the detection run got the arguments of the person");
}
