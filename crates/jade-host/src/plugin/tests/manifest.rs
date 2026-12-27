use crate::plugin::Export;
use crate::plugin::Interface;
use crate::plugin::Manifest;
use crate::plugin::ManifestError;

const COMPLETE: &str = r#"
identifier = "acp"
name = "Generic ACP"
version = "1.2.3"
host_api_version = "0.7.0"
interfaces = ["programs"]
exports = ["driver"]
programs = ["git"]
component = "components/plugin.wasm"

[[agents]]
identifier = "claude-code"
name = "Claude Code"
program = "claude"
arguments = ["--acp"]
install_hint = "npm install"
session_tools = true

[[agents]]
identifier = "custom"
name = "Custom"
program = "/opt/custom/agent"
"#;

fn parse(text: &str) -> Result<Manifest, ManifestError> {
	return Manifest::parse(text);
}

fn minimal(extra: &str) -> String {
	return format!("identifier = \"one\"\nname = \"One\"\nversion = \"0.1.0\"\nhost_api_version = \"0.7.0\"\n{extra}");
}

#[test]
fn manifest_reads_every_field() {
	let manifest = parse(COMPLETE).expect("a valid manifest");

	assert_eq!(manifest.identifier, "acp");
	assert_eq!(manifest.version.to_string(), "1.2.3");
	assert_eq!(manifest.host_api_version.to_string(), "0.7.0");
	assert!(manifest.interfaces.contains(&Interface::Programs));
	assert!(manifest.has_export(Export::Driver));
	assert_eq!(manifest.programs, ["git"]);
	assert_eq!(manifest.component.as_deref(), Some(std::path::Path::new("components/plugin.wasm")));
	assert_eq!(manifest.agents.len(), 2);
	assert_eq!(manifest.agents[0].arguments, ["--acp"]);
}

#[test]
fn manifest_names_the_programs_of_its_agents_but_not_paths() {
	let manifest = parse(COMPLETE).expect("a valid manifest");

	let named: Vec<&str> = manifest.named_programs().collect();

	assert_eq!(named, ["git", "claude"]);
}

#[test]
fn manifest_needs_no_component_and_no_agents() {
	let manifest = parse(&minimal("")).expect("a valid manifest");

	assert!(manifest.component.is_none());
	assert_eq!(manifest.agents.len(), 0);
}

#[test]
fn manifest_refuses_an_unknown_key() {
	assert!(matches!(parse(&minimal("colour = \"red\"")), Err(ManifestError::Parse { .. })));
}

#[test]
fn manifest_refuses_an_unknown_interface() {
	assert!(matches!(parse(&minimal("interfaces = [\"files\"]")), Err(ManifestError::Parse { .. })));
}

#[test]
fn manifest_refuses_an_unknown_export() {
	assert!(matches!(parse(&minimal("exports = [\"agents\"]")), Err(ManifestError::Parse { .. })));
}

#[test]
fn manifest_refuses_exports_without_a_component() {
	let result = parse(&minimal("exports = [\"driver\"]"));

	assert!(matches!(result, Err(ManifestError::Invalid { ref key, .. }) if key == "exports"));
}

#[test]
fn manifest_refuses_a_component_outside_its_folder() {
	for component in ["../plugin.wasm", "/etc/plugin.wasm", ""] {
		let result = parse(&minimal(&format!("component = \"{component}\"")));

		assert!(matches!(result, Err(ManifestError::Invalid { ref key, .. }) if key == "component"), "{component}");
	}
}

#[test]
fn manifest_reads_the_server_and_what_it_exports() {
	let manifest = parse(&minimal("server = \"server.js\"\nexports = [\"driver\"]")).expect("a valid manifest");

	assert_eq!(manifest.server.as_deref(), Some(std::path::Path::new("server.js")));
	assert_eq!(manifest.component, None);
	assert!(manifest.has_export(Export::Driver));
}

#[test]
fn manifest_refuses_a_server_outside_its_folder() {
	for server in ["../server.js", "/etc/server.js", ""] {
		let result = parse(&minimal(&format!("server = \"{server}\"")));

		assert!(matches!(result, Err(ManifestError::Invalid { ref key, .. }) if key == "server"), "{server}");
	}
}

#[test]
fn manifest_refuses_a_server_next_to_a_component() {
	let result = parse(&minimal("server = \"server.js\"\ncomponent = \"plugin.wasm\""));

	assert!(matches!(result, Err(ManifestError::Invalid { ref key, .. }) if key == "server"));
}

#[test]
fn manifest_refuses_an_identifier_with_capitals() {
	let text = minimal("").replace("\"one\"", "\"One\"");

	assert!(matches!(parse(&text), Err(ManifestError::Invalid { ref key, .. }) if key == "identifier"));
}

#[test]
fn manifest_refuses_a_program_that_is_a_path() {
	assert!(matches!(parse(&minimal("programs = [\"bin/git\"]")), Err(ManifestError::Invalid { .. })));
}

#[test]
fn manifest_refuses_the_identifier_that_stands_for_the_host() {
	let text = minimal("").replace("identifier = \"one\"", "identifier = \"host\"");

	assert!(matches!(parse(&text), Err(ManifestError::Invalid { ref key, .. }) if key == "identifier"));
}

#[test]
fn manifest_refuses_two_agents_with_the_same_identifier() {
	let agent = "[[agents]]\nidentifier = \"a\"\nname = \"A\"\nprogram = \"a\"\n";
	let result = parse(&minimal(&format!("{agent}{agent}")));

	assert!(matches!(result, Err(ManifestError::Invalid { .. })));
}

#[test]
fn manifest_refuses_an_agent_without_a_program() {
	let result = parse(&minimal("[[agents]]\nidentifier = \"a\"\nname = \"A\"\nprogram = \"\"\n"));

	assert!(matches!(result, Err(ManifestError::Invalid { ref key, .. }) if key == "agents[0].program"));
}

#[test]
fn manifest_takes_one_view_of_each_kind_that_its_code_answers_for() {
	let view = |name: &str| return format!("[[views]]\nkind = \"changes\"\nname = \"{name}\"\n");
	let with_code = |views: &str| return parse(&minimal(&format!("server = \"server.js\"\n{views}")));

	assert_eq!(with_code(&view("Changes")).expect("a valid manifest").views.len(), 1);
	assert!(matches!(parse(&minimal(&view("Changes"))), Err(ManifestError::Invalid { ref key, .. }) if key == "views"));

	for (views, refused) in [(view("a") + &view("b"), "views[1].kind"), (view(" "), "views[0].name")] {
		assert!(matches!(with_code(&views), Err(ManifestError::Invalid { ref key, .. }) if key == refused), "{views}");
	}
}

#[test]
fn host_api_of_every_patch_is_supported_and_of_another_series_is_not() {
	let manifest = parse(&minimal("")).expect("a valid manifest");
	let supports = |version: &str| {
		let manifest = Manifest { host_api_version: version.parse().expect("a version"), ..manifest.clone() };

		return manifest.targets_supported_host_api();
	};

	assert!(["0.7.0", "0.7.7"].into_iter().all(supports));
	assert!(!["0.6.0", "0.8.0", "1.7.0", "0.7.0-beta.1"].into_iter().any(supports));
}

#[test]
fn manifest_refuses_files_outside_of_the_plugin_and_their_folder_without_any() {
	let agent = "[[agents]]\nidentifier = \"a\"\nname = \"A\"\nprogram = \"a\"\n";
	let outside = parse(&minimal(&format!("{agent}files = [\"../a.js\"]\n")));
	let none = parse(&minimal(&format!("{agent}arguments = [\"{{files}}/a.js\"]\n")));

	assert!(matches!(outside, Err(ManifestError::Invalid { ref key, .. }) if key == "agents[0].files[0]"));
	assert!(matches!(none, Err(ManifestError::Invalid { ref key, .. }) if key == "agents[0].arguments"));
}
