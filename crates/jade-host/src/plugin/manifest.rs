use super::agent::AgentDeclaration;
use super::error::ManifestError;
use super::setting::Setting;
use super::view::DeclaredViewKind;
use super::view::ViewDeclaration;
use jade_protocol::HOST_SETTINGS;
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

/// The name of the manifest file at the root of a plugin's folder.
pub const MANIFEST_FILE_NAME: &str = "plugin.toml";

/// The series of the host API that the host supports, as `(major, minor)`.
/// Every patch version of a series is supported (D-0032).
pub const SUPPORTED_HOST_API: &[(u64, u64)] = &[(0, 7)];

/// A host interface that a plugin can import (D-0034).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interface {
	/// `jade:host/programs`: finding and running the programs the manifest names.
	Programs,

	/// `jade:host/background-programs`: starting the programs the manifest names
	/// beside the plugin (T-0241). The plugin then exports `program-events`.
	BackgroundPrograms,
}

impl Interface {
	/// The interface with this name in `wit/host.wit`.
	pub(super) fn from_name(name: &str) -> Option<Self> {
		return match name {
			"programs" => Some(Self::Programs),
			"background-programs" => Some(Self::BackgroundPrograms),
			_ => None,
		};
	}
}

/// An interface that a plugin's component exports besides `agents`, which
/// every component exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Export {
	/// `jade:host/driver`: driving the sessions of the plugin's agents (D-0080).
	Driver,

	/// `jade:host/worktree-events`: what the plugin knows about repositories and their
	/// worktrees (T-0248). It answers through `jade:host/worktrees`.
	WorktreeEvents,
}

/// What a plugin declares about itself, read from `plugin.toml` without running
/// the plugin (D-0032, D-0044).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
	/// Stable identifier of the plugin: lower case letters, digits and hyphens.
	pub identifier: String,

	/// Name shown to the person.
	pub name: String,

	/// The version of the plugin.
	pub version: Version,

	/// The version of the host API that the plugin targets.
	pub host_api_version: Version,

	/// The host interfaces the plugin may use. The host links only these to a
	/// component, and a server that uses another one gets an error.
	#[serde(default)]
	pub interfaces: BTreeSet<Interface>,

	/// The interfaces the plugin exports besides `agents`. The host calls only
	/// these. It checks them when it loads a component, and with the first
	/// instance of a server. The agents of a plugin without a driver start no
	/// session.
	#[serde(default)]
	pub exports: BTreeSet<Export>,

	/// Programs the plugin may find and run, by name. The programs of its agents
	/// count as named.
	#[serde(default)]
	pub programs: Vec<String>,

	/// The `server.js`, as a path inside the plugin's folder: one module in
	/// JavaScript with everything inside it (D-0112). A plugin has a server or a
	/// component, never both. One without either still declares agents.
	pub server: Option<PathBuf>,

	/// The component, as a path inside the plugin's folder.
	pub component: Option<PathBuf>,

	/// The agents the plugin declares.
	#[serde(default)]
	pub agents: Vec<AgentDeclaration>,

	/// The views the plugin declares, at most one of each kind (T-0242).
	#[serde(default)]
	pub views: Vec<ViewDeclaration>,

	/// The settings the plugin declares. A person sets them in the configuration
	/// file, under `[plugins.<identifier>.settings]` (D-0085).
	#[serde(default)]
	pub settings: Vec<Setting>,
}

impl Manifest {
	/// Reads and validates the manifest at `path`.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be read, is not valid TOML, has an
	/// unknown key or a value of the wrong type, or has a value that is not
	/// valid.
	pub fn load(path: &Path) -> Result<Self, ManifestError> {
		let text =
			fs::read_to_string(path).map_err(|source| ManifestError::Read { path: path.to_path_buf(), source })?;

		return Self::parse(&text);
	}

	/// Parses and validates manifest text.
	///
	/// # Errors
	///
	/// Returns an error when the text is not valid TOML, has an unknown key or a
	/// value of the wrong type, or has a value that is not valid.
	pub fn parse(text: &str) -> Result<Self, ManifestError> {
		let manifest: Self =
			toml::from_str(text).map_err(|error| ManifestError::Parse { detail: error.to_string() })?;

		manifest.validate()?;

		return Ok(manifest);
	}

	/// Whether the component exports `interface`, as the manifest declares.
	#[must_use]
	pub fn has_export(&self, interface: Export) -> bool {
		return self.exports.contains(&interface);
	}

	/// The view of this kind, when the manifest declares it.
	#[must_use]
	pub fn view(&self, kind: DeclaredViewKind) -> Option<&ViewDeclaration> {
		return self.views.iter().find(|view| return view.kind == kind);
	}

	/// Whether the host supports the host API version that the plugin targets.
	#[must_use]
	pub fn targets_supported_host_api(&self) -> bool {
		let version = &self.host_api_version;

		return version.pre.is_empty()
			&& SUPPORTED_HOST_API
				.iter()
				.any(|&(major, minor)| return version.major == major && version.minor == minor);
	}

	/// The programs the plugin may find and run: the ones it names and the ones
	/// its agents run, when they are names and not paths (D-0034).
	pub fn named_programs(&self) -> impl Iterator<Item = &str> {
		let agents = self.agents.iter().map(|agent| return agent.program.as_str());

		return self
			.programs
			.iter()
			.map(String::as_str)
			.chain(agents)
			.filter(|program| return !program.contains('/'));
	}

	fn validate(&self) -> Result<(), ManifestError> {
		validate_identifier(&self.identifier)?;

		if self.identifier == HOST_SETTINGS {
			return Err(ManifestError::invalid("identifier", "the name stands for the host itself"));
		}

		if self.name.trim().is_empty() {
			return Err(ManifestError::invalid("name", "the value cannot be empty"));
		}

		for (index, program) in self.programs.iter().enumerate() {
			if program.is_empty() || program.contains(['/', '\\', '\0']) {
				return Err(ManifestError::invalid(
					format!("programs[{index}]"),
					"a program is a name, not a path, and cannot be empty",
				));
			}
		}

		self.validate_code()?;

		let mut identifiers = BTreeSet::new();

		for (index, agent) in self.agents.iter().enumerate() {
			agent.validate(index)?;

			if !identifiers.insert(agent.identifier.as_str()) {
				return Err(ManifestError::invalid(
					format!("agents[{index}].identifier"),
					format!("the identifier {} is used twice", agent.identifier),
				));
			}
		}

		let mut kinds = BTreeSet::new();

		for (index, view) in self.views.iter().enumerate() {
			view.validate(index)?;

			if !kinds.insert(view.kind) {
				return Err(ManifestError::invalid(format!("views[{index}].kind"), "the kind is used twice"));
			}
		}

		let mut keys = BTreeSet::new();

		for (index, setting) in self.settings.iter().enumerate() {
			if !keys.insert(setting.key.as_str()) {
				return Err(ManifestError::invalid(
					format!("settings[{index}].key"),
					format!("the key {} is used twice", setting.key),
				));
			}
		}

		return Ok(());
	}

	/// Checks the server or the component, and that something exports what the
	/// manifest says.
	fn validate_code(&self) -> Result<(), ManifestError> {
		if let Some(server) = &self.server {
			validate_file("server", server)?;
		}

		if let Some(component) = &self.component {
			validate_file("component", component)?;
		}

		if self.server.is_some() && self.component.is_some() {
			return Err(ManifestError::invalid("server", "a plugin has a server or a component, never both"));
		}

		if self.server.is_none() && self.component.is_none() && !self.exports.is_empty() {
			return Err(ManifestError::invalid("exports", "a plugin without a server or a component exports nothing"));
		}

		if self.server.is_none() && self.component.is_none() && !self.views.is_empty() {
			return Err(ManifestError::invalid("views", "a plugin without a server or a component has no views"));
		}

		return Ok(());
	}
}

/// Checks the path of a file of the plugin, which is the value of `key`.
pub(super) fn validate_file(key: &str, file: &Path) -> Result<(), ManifestError> {
	let inside = file.components().all(|part| return matches!(part, Component::Normal(_)));

	if file.as_os_str().is_empty() || !inside {
		return Err(ManifestError::invalid(key, "the path must be relative and stay inside the plugin's folder"));
	}

	return Ok(());
}

fn validate_identifier(identifier: &str) -> Result<(), ManifestError> {
	let valid = !identifier.is_empty()
		&& identifier
			.chars()
			.all(|character| return character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-');

	if !valid {
		return Err(ManifestError::invalid(
			"identifier",
			"use lower case letters, digits and hyphens, and at least one character",
		));
	}

	return Ok(());
}
