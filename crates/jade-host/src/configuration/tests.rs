use super::Configuration;
use super::ConfigurationError;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::time::Duration;

type TestResult = Result<(), Box<dyn Error>>;

fn environment(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
	return pairs
		.iter()
		.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
		.collect();
}

#[test]
fn empty_file_gives_the_defaults() -> TestResult {
	assert_eq!(Configuration::parse("")?, Configuration::default());

	return Ok(());
}

#[test]
fn missing_explicit_file_is_an_error() -> TestResult {
	let directory = tempfile::tempdir()?;
	let error = Configuration::load(Some(&directory.path().join("config.toml"))).unwrap_err();

	assert!(matches!(error, ConfigurationError::Read { .. }));

	return Ok(());
}

#[test]
fn loads_a_file_from_a_path() -> TestResult {
	let directory = tempfile::tempdir()?;
	let path = directory.path().join("config.toml");
	fs::write(&path, "[environment]\nadd = { A = \"1\" }\n")?;

	let configuration = Configuration::load(Some(&path))?;

	assert_eq!(configuration.environment.add, environment(&[("A", "1")]));

	return Ok(());
}

#[test]
fn parses_environment_changes_and_plugin_settings() -> TestResult {
	let configuration = Configuration::parse(
		r#"
[environment]
add = { EDITOR = "hx" }
replace = { PATH = "/bin" }
remove = ["SECRET"]

[plugins.mine.settings]
verbose = true
program = "/opt/mine/bin/mine"
arguments = ["--acp"]

[plugins.bare]
"#,
	)?;

	let settings = &configuration.plugins["mine"].settings;

	assert_eq!(configuration.environment.remove, ["SECRET"]);
	assert_eq!(configuration.plugins.len(), 2);
	assert_eq!(settings["verbose"], toml::Value::Boolean(true));
	assert_eq!(settings["arguments"].as_array().map(Vec::len), Some(1));
	assert!(configuration.plugins["bare"].settings.is_empty());

	return Ok(());
}

#[test]
fn environment_changes_apply_in_order() -> TestResult {
	let configuration = Configuration::parse(
		r#"
[environment]
add = { KEPT = "new", FRESH = "new" }
replace = { REPLACED = "new" }
remove = ["GONE"]
"#,
	)?;

	let mut captured = environment(&[("KEPT", "old"), ("REPLACED", "old"), ("GONE", "old")]);

	configuration.environment.apply(&mut captured);

	assert_eq!(captured, environment(&[("KEPT", "old"), ("FRESH", "new"), ("REPLACED", "new")]));

	return Ok(());
}

#[test]
fn unknown_key_names_the_key() {
	let error = Configuration::parse("colour = \"red\"\n").unwrap_err();

	assert!(error.to_string().contains("colour"), "{error}");
}

#[test]
fn unknown_plugin_key_names_the_key() {
	let error = Configuration::parse("[plugins.mine]\nspeed = 1\n").unwrap_err();

	assert!(error.to_string().contains("speed"), "{error}");
}

#[test]
fn the_old_agents_list_is_an_error_that_names_the_key() {
	let text = "[[agents]]\nidentifier = \"a\"\nname = \"A\"\nprogram = \"a\"\n";
	let error = Configuration::parse(text).unwrap_err();

	assert!(matches!(&error, ConfigurationError::Invalid { key, .. } if key == "agents"), "{error}");
	assert!(error.to_string().contains("agents"), "{error}");
}

#[test]
fn an_empty_agents_list_is_an_error_too() {
	let error = Configuration::parse("agents = []\n").unwrap_err();

	assert!(error.to_string().contains("agents"), "{error}");
}

#[test]
fn wrong_type_names_the_key() {
	let error = Configuration::parse("[environment]\nremove = \"SECRET\"\n").unwrap_err();

	assert!(error.to_string().contains("remove"), "{error}");
}

#[test]
fn error_names_the_file() -> TestResult {
	let directory = tempfile::tempdir()?;
	let path = directory.path().join("config.toml");
	fs::write(&path, "colour = 1\n")?;

	let error = Configuration::load(Some(&path)).unwrap_err();

	assert!(error.to_string().contains("config.toml"), "{error}");

	return Ok(());
}

#[test]
fn rejects_a_variable_name_with_an_equals_sign() {
	let error = Configuration::parse("[environment]\nadd = { \"A=B\" = \"1\" }\n").unwrap_err();

	assert!(error.to_string().contains("environment.add"), "{error}");
}

#[test]
fn the_agent_start_limit_is_120_seconds_without_a_value() -> TestResult {
	assert_eq!(Configuration::parse("")?.sessions.start_limit(), Duration::from_secs(120));

	return Ok(());
}

#[test]
fn the_agent_start_limit_comes_from_the_file() -> TestResult {
	let configuration = Configuration::parse(
		"[sessions]
start_limit_seconds = 30
",
	)?;

	assert_eq!(configuration.sessions.start_limit(), Duration::from_secs(30));

	return Ok(());
}

#[test]
fn an_agent_start_limit_of_zero_is_an_error() {
	let error = Configuration::parse(
		"[sessions]
start_limit_seconds = 0
",
	)
	.unwrap_err();

	assert!(error.to_string().contains("sessions.start_limit_seconds"), "{error}");
}

#[test]
fn a_limit_of_started_sessions_that_no_host_can_run_is_an_error() {
	let error = Configuration::parse("[sessions]\nstarted_at_once = 65\n").unwrap_err();

	assert!(
		error
			.to_string()
			.contains("sessions.started_at_once: the limit must be at most 64"),
		"{error}"
	);
}

#[test]
fn an_agent_is_woken_at_least_once_before_it_waits_for_the_person() {
	for wakes in [0, 1001] {
		let error = Configuration::parse(&format!("[sessions]\nwakes_in_a_row = {wakes}\n")).unwrap_err();

		assert!(
			error
				.to_string()
				.contains("sessions.wakes_in_a_row: the limit must be from 1 to 1000"),
			"{error}"
		);
	}

	let configuration = Configuration::parse("[sessions]\nwakes_in_a_row = 12\n").expect("a valid file");

	assert_eq!(configuration.sessions.wakes_in_a_row, Some(12));
}
