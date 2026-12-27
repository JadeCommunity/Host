use super::agent::AgentDeclaration;
use super::manifest::Manifest;
use super::programs::AgentProgram;
use super::setting::ARGUMENTS_KEY;
use super::setting::ENVIRONMENT_KEY;
use super::setting::PROGRAM_KEY;
use super::setting::RESERVED_SETTING_KEYS;
use super::setting::Setting;
use super::setting::SettingKind;
use super::setting::SettingValue;
use crate::configuration::PluginConfiguration;
use crate::environment::HostEnvironment;
use jade_protocol::SettingSource;
use jade_protocol::SwitchState;
use std::collections::BTreeMap;
use std::path::PathBuf;
use thiserror::Error;

/// The key under which the host keeps that a client turned a plugin off, beside its
/// settings. No setting of a plugin has a dot in its key.
pub const ENABLED_KEY: &str = "plugin.enabled";

/// Something in the configuration file, or in the values that
/// clients set, that the host cannot use.
///
/// The host keeps running, the setting takes its default, and the problem
/// goes to the host's status (D-0085).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SettingsProblem {
	/// The file has settings for a plugin that is not loaded.
	#[error("the configuration has settings for the plugin {plugin}, and no loaded plugin has that identifier")]
	UnknownPlugin { plugin: String },

	/// The file sets a key that the plugin does not declare.
	#[error("the configuration sets {key}, and the plugin {plugin} does not declare a setting with that key")]
	UnknownSetting { plugin: String, key: String },

	/// The file sets a standard setting of an agent for a plugin that does not
	/// have exactly one agent. D-0085 leaves open how the standard settings are
	/// named for several agents.
	#[error(
		"the configuration sets {key}, a standard setting of an agent, and the plugin {plugin} declares {agents} \
		 agents; the standard settings exist only for a plugin with one agent"
	)]
	AmbiguousAgent { plugin: String, key: String, agents: usize },

	/// The value of a setting is not valid, so the setting takes its default.
	#[error("the setting {key} of the plugin {plugin} takes its default, because its value is not valid: {reason}")]
	InvalidValue { plugin: String, key: String, reason: String },

	/// The value that the host keeps for a setting no longer passes its
	/// check, as when a new version of the plugin changed the setting, so the
	/// setting takes its default.
	#[error(
		"the setting {key} of the plugin {plugin} takes its default, because the value that the host keeps is not \
		 valid: {reason}"
	)]
	InvalidStoredValue { plugin: String, key: String, reason: String },
}

/// The three settings that every plugin with an agent has, without declaring
/// them (D-0085), as starting the agent needs them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StandardSettings {
	/// The program that starts the agent, instead of the one in the manifest.
	pub program: Option<String>,

	/// Arguments that go after the ones of the plugin.
	pub arguments: Vec<String>,

	/// Variables for this agent only. They win over the ones of the manifest.
	pub environment: BTreeMap<String, String>,
}

/// A setting of a plugin, with its value and where the value comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingEntry {
	pub setting: Setting,
	pub value: SettingValue,

	/// Where the value comes from (D-0085, D-0102). A value that is not valid
	/// leaves the default in its place, and is still the source.
	pub source: SettingSource,
}

/// The settings of one plugin, each with its value.
///
/// The declared settings come first, then the standard settings of its agent.
/// A value comes from the configuration file, or else from what a client
/// set, or else it is the default.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginSettings {
	/// Whether the plugin is on, and who says so (T-0246).
	switch: SwitchState,

	entries: Vec<SettingEntry>,
	problems: Vec<SettingsProblem>,
}

impl PluginSettings {
	/// The settings of a plugin whose configuration says nothing.
	#[must_use]
	pub fn defaults(manifest: &Manifest) -> Self {
		return Self::resolve(manifest, None, None);
	}

	/// Gives each setting of `manifest` its value: the one of `configuration`,
	/// the file, which wins (D-0085), or else the one of `stored`, the values
	/// that the host keeps (D-0102), or else its default. A value that is not
	/// valid leaves the default in its place, and goes to
	/// [`problems`](Self::problems).
	///
	/// A plugin with exactly one agent has the standard settings of D-0085
	/// after the ones it declares. A value that the host keeps for a key
	/// that the plugin no longer has is left alone, so a later version of the
	/// plugin that has the key again finds it.
	#[must_use]
	pub fn resolve(
		manifest: &Manifest,
		configuration: Option<&PluginConfiguration>,
		stored: Option<&BTreeMap<String, toml::Value>>,
	) -> Self {
		let empty = BTreeMap::new();
		let file = configuration.map_or(&empty, |configuration| return &configuration.settings);
		let stored = stored.unwrap_or(&empty);

		let standard = match manifest.agents.as_slice() {
			[agent] => standard_settings(agent),
			_ => Vec::new(),
		};

		let settings: Vec<Setting> = manifest.settings.iter().cloned().chain(standard).collect();

		let settings = Self::resolve_all(&manifest.identifier, manifest.agents.len(), settings, file, stored);

		return Self { switch: switch(configuration, stored), ..settings };
	}

	/// Whether the plugin is on, and where that comes from.
	#[must_use]
	pub const fn switch(&self) -> &SwitchState {
		return &self.switch;
	}

	/// Gives each one of `settings` its value, as [`resolve`](Self::resolve) does
	/// for those of a plugin. `plugin` has `agents` agents, or is the host.
	pub(crate) fn resolve_all(
		plugin: &str,
		agents: usize,
		settings: Vec<Setting>,
		file: &BTreeMap<String, toml::Value>,
		stored: &BTreeMap<String, toml::Value>,
	) -> Self {
		let mut problems = Vec::new();
		let mut entries = Vec::with_capacity(settings.len());

		for setting in settings {
			let (supplied, source) = match (file.get(&setting.key), stored.get(&setting.key)) {
				(Some(value), _) => (value, SettingSource::File),
				(None, Some(value)) => (value, SettingSource::Client),
				(None, None) => {
					entries.push(SettingEntry {
						value: setting.default.clone(),
						source: SettingSource::Default,
						setting,
					});

					continue;
				}
			};

			let value = setting.kind.check(supplied).unwrap_or_else(|reason| {
				let (plugin, key) = (plugin.to_owned(), setting.key.clone());

				problems.push(if source == SettingSource::Client {
					SettingsProblem::InvalidStoredValue { plugin, key, reason }
				} else {
					SettingsProblem::InvalidValue { plugin, key, reason }
				});

				return setting.default.clone();
			});

			entries.push(SettingEntry { setting, value, source });
		}

		for key in file.keys() {
			if entries.iter().any(|entry| return entry.setting.key == *key) {
				continue;
			}

			if agents > 1 && RESERVED_SETTING_KEYS.contains(&key.as_str()) {
				problems.push(SettingsProblem::AmbiguousAgent { plugin: plugin.to_owned(), key: key.clone(), agents });

				continue;
			}

			problems.push(SettingsProblem::UnknownSetting { plugin: plugin.to_owned(), key: key.clone() });
		}

		return Self { switch: SwitchState { enabled: true, source: SettingSource::Default }, entries, problems };
	}

	/// The declared settings, in the order of the manifest, each with its
	/// value. This is what the plugin gets in its calls.
	pub fn iter(&self) -> impl Iterator<Item = (&Setting, &SettingValue)> {
		return self
			.entries
			.iter()
			.filter(|entry| return !entry.setting.kind.is_host_only())
			.map(|entry| return (&entry.setting, &entry.value));
	}

	/// Every setting: the declared ones, then the standard settings of the
	/// agent, each with its value and source.
	#[must_use]
	pub fn all(&self) -> &[SettingEntry] {
		return &self.entries;
	}

	/// The setting with this key, declared or standard.
	#[must_use]
	pub fn entry(&self, key: &str) -> Option<&SettingEntry> {
		return self.entries.iter().find(|entry| return entry.setting.key == key);
	}

	/// The standard settings of the plugin's agent. They are empty for a plugin
	/// that does not declare exactly one agent, and the program is there only
	/// when it is not the one of the manifest.
	#[must_use]
	pub fn standard(&self) -> StandardSettings {
		let mut standard = StandardSettings::default();

		for entry in &self.entries {
			match (&entry.setting.kind, &entry.value) {
				(SettingKind::Program, SettingValue::Text(program)) if entry.value != entry.setting.default => {
					standard.program = Some(program.clone());
				}
				(SettingKind::Arguments, SettingValue::Arguments(arguments)) => {
					standard.arguments.clone_from(arguments);
				}
				(SettingKind::Variables, SettingValue::Variables(variables)) => {
					standard.environment.clone_from(variables);
				}
				_ => {}
			}
		}

		return standard;
	}

	/// What was wrong in the configuration of this plugin.
	#[must_use]
	pub fn problems(&self) -> &[SettingsProblem] {
		return &self.problems;
	}

	/// What runs when the plugin asks for the program of its agent by name: the
	/// program and the variables that start the agent. Nothing for a plugin
	/// that does not declare exactly one agent, which has no standard settings.
	pub(super) fn agent_program(&self, manifest: &Manifest) -> Option<AgentProgram> {
		let [agent] = manifest.agents.as_slice() else {
			return None;
		};

		let AgentLaunch { program, environment, .. } = AgentLaunch::new(agent, &self.standard(), &[], &BTreeMap::new());

		return Some(AgentProgram { name: agent.program.clone(), program, environment });
	}
}

/// Whether a plugin is on: as the file says, or else as a client chose. Every plugin
/// is on until somebody turns it off.
fn switch(configuration: Option<&PluginConfiguration>, stored: &BTreeMap<String, toml::Value>) -> SwitchState {
	if let Some(enabled) = configuration.and_then(|configuration| return configuration.enabled) {
		return SwitchState { enabled, source: SettingSource::File };
	}

	let Some(enabled) = stored.get(ENABLED_KEY).and_then(toml::Value::as_bool) else {
		return SwitchState { enabled: true, source: SettingSource::Default };
	};

	return SwitchState { enabled, source: SettingSource::Client };
}

/// The standard settings of `agent`, with their defaults: the program of the
/// manifest, no more arguments and no more variables.
fn standard_settings(agent: &AgentDeclaration) -> Vec<Setting> {
	return vec![
		Setting {
			key: PROGRAM_KEY.to_owned(),
			title: "Program".to_owned(),
			description: "The program that starts the agent. A name without a slash is searched on the host's PATH."
				.to_owned(),
			kind: SettingKind::Program,
			default: SettingValue::Text(agent.program.clone()),
		},
		Setting {
			key: ARGUMENTS_KEY.to_owned(),
			title: "Arguments".to_owned(),
			description: "Arguments that go after the ones of the plugin.".to_owned(),
			kind: SettingKind::Arguments,
			default: SettingValue::Arguments(Vec::new()),
		},
		Setting {
			key: ENVIRONMENT_KEY.to_owned(),
			title: "Variables".to_owned(),
			description: "Variables for this agent only. They win over the ones of the plugin.".to_owned(),
			kind: SettingKind::Variables,
			default: SettingValue::Variables(BTreeMap::new()),
		},
	];
}

/// What starts an agent: the program, its arguments and the variables of the
/// agent. The host's environment (D-0043) comes under the variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLaunch {
	/// The program. The host searches its PATH when it has no slash.
	pub program: String,

	/// The arguments of the plugin, then the ones of the person.
	pub arguments: Vec<String>,

	/// The variables of the manifest, with the ones of the person on top.
	pub environment: BTreeMap<String, String>,
}

impl AgentLaunch {
	/// Works out what starts `agent`, from its declaration and the standard
	/// settings of its plugin. The arguments and the variables that the driver
	/// returned for one run, a session or the listing of the models, go between
	/// those of the manifest and those of the person (D-0085).
	#[must_use]
	pub fn new(
		agent: &AgentDeclaration,
		standard: &StandardSettings,
		driver_arguments: &[String],
		driver_environment: &BTreeMap<String, String>,
	) -> Self {
		let mut arguments =
			Vec::with_capacity(agent.arguments.len() + driver_arguments.len() + standard.arguments.len());
		arguments.extend(agent.arguments.iter().cloned());
		arguments.extend(driver_arguments.iter().cloned());
		arguments.extend(standard.arguments.iter().cloned());

		let mut environment = agent.environment.clone();

		for variables in [driver_environment, &standard.environment] {
			environment.extend(variables.iter().map(|(name, value)| return (name.clone(), value.clone())));
		}

		return Self {
			program: standard.program.clone().unwrap_or_else(|| return agent.program.clone()),
			arguments,
			environment,
		};
	}

	/// Looks for the program the way the host does for an agent (D-0043).
	#[must_use]
	pub fn availability(&self, environment: &HostEnvironment) -> Availability {
		if let Some(path) = environment.find_program(&self.program) {
			return Availability::Found(path);
		}

		if self.program.contains('/') {
			return Availability::Missing { searched: vec![PathBuf::from(&self.program)] };
		}

		return Availability::Missing { searched: environment.search_path() };
	}
}

/// Whether the program of an agent is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
	/// The program is an executable file at this path.
	Found(PathBuf),

	/// The program is not there. `searched` is the path of the program when it
	/// has a slash, and the folders of the host's PATH otherwise.
	Missing { searched: Vec<PathBuf> },
}
