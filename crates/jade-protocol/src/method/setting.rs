use super::Empty;
use super::Method;
use super::NoError;
use super::error::method_error;
use crate::PluginIdentifier;
use crate::PluginSettings;
use crate::SettingValue;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// `setting/list`: the settings of every loaded plugin and of the host, with
/// their values (T-0081).
#[derive(Debug, Clone, Copy)]
pub struct SettingList;

impl Method for SettingList {
	const NAME: &'static str = "setting/list";
	const CHANGES_STATE: bool = false;

	type Parameters = Empty;
	type Result = SettingListResult;
	type Error = NoError;
}

/// The result of `setting/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingListResult {
	/// The loaded plugins, ordered by identifier.
	pub plugins: Vec<PluginSettings>,

	/// The settings of the host itself (T-0200). Absent from a host that is older
	/// than the field.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub host: Option<PluginSettings>,

	/// The sequence number of the topic `settings` that the list reflects.
	pub sequence: u64,
}

/// `setting/set`: changes the value of a setting of a plugin, which the host
/// keeps for the profile, or resets it to its default, and returns the
/// settings of the plugin (T-0081).
///
/// The value reaches the next start of the agent and the next detection.
/// Sessions that run keep the values they started with (D-0085). A value of the
/// host holds at once.
#[derive(Debug, Clone, Copy)]
pub struct SettingSet;

impl Method for SettingSet {
	const NAME: &'static str = "setting/set";
	const CHANGES_STATE: bool = true;

	type Parameters = SettingSetParameters;
	type Result = PluginSettings;
	type Error = SettingSetError;
}

/// The parameters of `setting/set`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingSetParameters {
	/// The plugin, or `host` for a setting of the host.
	pub plugin: PluginIdentifier,

	/// The key of the setting.
	pub key: String,

	/// The new value. Left out, the setting goes back to its default.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub value: Option<SettingValue>,
}

method_error! {
	/// The errors of `setting/set`.
	pub enum SettingSetError {
		PluginNotFound,
		SettingNotFound,
		SettingSetInFile,
		SettingValueInvalid,
	}
}
