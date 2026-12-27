use crate::PluginIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;

/// What names the host where the methods of the settings name a plugin, because
/// the host has settings of its own (T-0200). No plugin has this identifier.
pub const HOST_SETTINGS: &str = "host";

/// The settings of one plugin, which a client draws as a form (D-0085,
/// D-0102). Those of the host itself have the same shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettings {
	pub plugin: PluginIdentifier,

	/// The version of the plugin.
	pub version: String,

	/// Whether the plugin comes with Jade, as the default plugins do (D-0084).
	pub built_in: bool,

	/// The settings that the plugin declares in the order of its manifest, then
	/// the standard settings of its agent: `program`, `arguments` and
	/// `environment` (D-0085). A plugin that does not declare exactly one
	/// agent has no standard settings.
	pub settings: Vec<Setting>,

	/// Whether the plugin is on. Absent for the host itself, and from a host that
	/// is older than the field, where every plugin is on (T-0246).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub switch: Option<SwitchState>,
}

/// Whether a plugin is on (D-0027). One that is off runs nothing, and the host
/// keeps its settings and its sessions. `plugin/switch` changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwitchState {
	pub enabled: bool,

	/// Where the choice comes from. The configuration file sets it with `enabled`
	/// under `[plugins.<identifier>]`, and a client shows it read only then.
	pub source: SettingSource,
}

/// A setting of a plugin, with its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
	/// The key of the setting, as the configuration file writes it under
	/// `[plugins.<identifier>.settings]`. That of a setting of the host starts with
	/// its table, such as `sessions.started_at_once`.
	pub key: String,

	/// The name of the setting, for the person.
	pub title: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	pub source: SettingSource,
	pub control: SettingControl,

	/// Why the value of the configuration file, or the one that the host
	/// keeps, is not valid, so the setting has its default.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub problem: Option<String>,
}

open_enum! {
	/// Where the value of a setting comes from.
	pub enum SettingSource {
		/// Nothing sets the setting, so it has its default.
		Default = "default",

		/// A client set the value, and the host keeps it.
		Client = "client",

		/// The configuration file sets the setting. It wins, and a client shows
		/// it read only (D-0085).
		File = "file",
	}
}

/// One value that a text setting allows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingChoice {
	pub value: String,

	/// The name of the value, for the person.
	pub label: String,
}

/// A setting that holds a text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextSettingControl {
	pub value: String,
	pub default: String,

	/// The values that the setting allows. Empty when it takes any text.
	pub choices: Vec<SettingChoice>,
}

/// A setting that holds a number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NumberSettingControl {
	pub value: f64,
	pub default: f64,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub minimum: Option<f64>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub maximum: Option<f64>,
}

/// A setting that holds an integer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IntegerSettingControl {
	pub value: i64,
	pub default: i64,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub minimum: Option<i64>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub maximum: Option<i64>,
}

/// A setting that is on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BooleanSettingControl {
	pub value: bool,
	pub default: bool,
}

/// The arguments of an agent, which go after the ones of its plugin. The
/// default is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArgumentsSettingControl {
	pub value: Vec<String>,
}

/// The variables of an agent, by name, which win over the ones of its plugin.
/// The default is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VariablesSettingControl {
	pub value: BTreeMap<String, String>,
}

open_union! {
	/// How the person changes a setting, with its value and its default.
	pub enum SettingControl(tag = "type") {
		/// A text, or a choice among the values of `choices`. The program of an
		/// agent is a text.
		Text(TextSettingControl) = "text",

		/// A number.
		Number(NumberSettingControl) = "number",

		/// An integer.
		Integer(IntegerSettingControl) = "integer",

		/// A switch.
		Boolean(BooleanSettingControl) = "boolean",

		/// A list of arguments.
		Arguments(ArgumentsSettingControl) = "arguments",

		/// A table of variables.
		Variables(VariablesSettingControl) = "variables",
	}
}

/// The value of a text setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextSettingValue {
	pub value: String,
}

/// The value of a number setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NumberSettingValue {
	pub value: f64,
}

/// The value of an integer setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IntegerSettingValue {
	pub value: i64,
}

/// The value of a boolean setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BooleanSettingValue {
	pub value: bool,
}

/// The arguments of an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArgumentsSettingValue {
	pub value: Vec<String>,
}

/// The variables of an agent, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VariablesSettingValue {
	pub value: BTreeMap<String, String>,
}

open_union! {
	/// A new value for a setting. Its type matches the setting's control.
	pub enum SettingValue(tag = "type") {
		/// A value of a text setting.
		Text(TextSettingValue) = "text",

		/// A value of a number setting. An integer fits it too.
		Number(NumberSettingValue) = "number",

		/// A value of an integer setting.
		Integer(IntegerSettingValue) = "integer",

		/// A value of a boolean setting.
		Boolean(BooleanSettingValue) = "boolean",

		/// A value of the arguments of an agent.
		Arguments(ArgumentsSettingValue) = "arguments",

		/// A value of the variables of an agent.
		Variables(VariablesSettingValue) = "variables",
	}
}
