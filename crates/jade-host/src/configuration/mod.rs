//! The host's TOML configuration file (D-0027).

use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;

pub use self::environment::EnvironmentChanges;
pub use self::error::ConfigurationError;
pub use self::paths::default_configuration_path;
pub use self::plugin::PluginConfiguration;
pub use self::sessions::DEFAULT_START_LIMIT;
pub use self::sessions::DEFAULT_STARTED_AT_ONCE;
pub use self::sessions::DEFAULT_WAKES_IN_A_ROW;
pub use self::sessions::MAXIMUM_STARTED_AT_ONCE;
pub use self::sessions::MAXIMUM_WAKES_IN_A_ROW;
pub use self::sessions::SessionsConfiguration;

pub(crate) use self::environment::is_valid_variable_name;

mod environment;
mod error;
mod paths;
mod plugin;
mod sessions;

#[cfg(test)]
mod tests;

/// The parsed and validated configuration of the host.
///
/// Every key is optional. An empty file and a missing default file both give
/// [`Configuration::default`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
	/// Changes to the environment that agents receive (D-0043).
	#[serde(default)]
	pub environment: EnvironmentChanges,

	/// What the file says about each plugin, by the plugin's identifier. The
	/// host checks the settings against the manifest of the plugin (D-0085).
	#[serde(default)]
	pub plugins: BTreeMap<String, PluginConfiguration>,

	/// How the host runs sessions.
	#[serde(default)]
	pub sessions: SessionsConfiguration,
}

impl Configuration {
	/// Loads the configuration.
	///
	/// With `path` set, the file must exist. Without it, the file at the
	/// default path (D-0076) is optional, and a missing file gives the
	/// defaults.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be read, when a key is unknown or
	/// has a value of the wrong type, or when a value is not valid.
	pub fn load(path: Option<&Path>) -> Result<Self, ConfigurationError> {
		if let Some(path) = path {
			return Self::load_file(path);
		}

		let Some(path) = default_configuration_path() else {
			return Ok(Self::default());
		};

		return match Self::load_file(&path) {
			Err(ConfigurationError::Read { source, .. }) if source.kind() == ErrorKind::NotFound => Ok(Self::default()),
			result => result,
		};
	}

	/// Parses and validates configuration text.
	///
	/// # Errors
	///
	/// Returns an error when a key is unknown or has a value of the wrong type,
	/// or when a value is not valid. The `agents` list of earlier versions is an
	/// error that names the key: the program, the arguments and the variables of
	/// an agent are settings of its plugin now (D-0085).
	pub fn parse(text: &str) -> Result<Self, ConfigurationError> {
		let table: toml::Table = toml::from_str(text)
			.map_err(|error| ConfigurationError::Parse { path: PathBuf::new(), detail: error.to_string() })?;

		if table.contains_key("agents") {
			return Err(ConfigurationError::invalid(
				"agents",
				"the list is gone; set the program, the arguments and the environment of an agent under \
				 [plugins.<identifier>.settings] (D-0085)",
			));
		}

		let configuration: Self = toml::from_str(text)
			.map_err(|error| ConfigurationError::Parse { path: PathBuf::new(), detail: error.to_string() })?;

		configuration.validate()?;

		return Ok(configuration);
	}

	fn load_file(path: &Path) -> Result<Self, ConfigurationError> {
		let text =
			fs::read_to_string(path).map_err(|source| ConfigurationError::Read { path: path.to_path_buf(), source })?;

		return Self::parse(&text).map_err(|error| error.in_file(path.to_path_buf()));
	}

	fn validate(&self) -> Result<(), ConfigurationError> {
		self.environment.validate()?;

		return self.sessions.validate();
	}
}
