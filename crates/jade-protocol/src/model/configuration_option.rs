use crate::ConfigurationOptionIdentifier;
use crate::ImageSupport;
use crate::SessionIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// What a configuration option is about, so that a client can put the
	/// common ones in their usual place.
	pub enum ConfigurationOptionCategory {
		/// The model that the agent uses.
		Model = "model",

		/// The mode of the agent, such as its permission mode. A v1 ACP agent's
		/// modes become an option of this category (D-0040).
		Mode = "mode",

		/// How much the model reasons.
		ThinkingLevel = "thinkingLevel",

		/// Anything else.
		Other = "other",
	}
}

/// One value that a select option can take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationOptionChoice {
	/// The value as the agent knows it.
	pub value: String,

	/// The name of the value, for the person.
	pub name: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	/// Whether the agent does everything without asking the person while this
	/// value holds, as in Claude Code's mode `bypassPermissions` (T-0152). Only
	/// a value of an option of category `mode` sets it, and a value that asks
	/// for some things or refuses them does not. Left out when it is false.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub unrestricted: bool,

	/// The images that a prompt can carry while this value holds, as in
	/// `AgentModel` (T-0022). Only a value of an option of category `model` sets
	/// it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub images: Option<ImageSupport>,
}

/// An option that takes one of a list of values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SelectControl {
	/// The value of the current choice.
	pub current_value: String,

	pub choices: Vec<ConfigurationOptionChoice>,
}

/// An option that is on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BooleanControl {
	pub current_value: bool,
}

open_union! {
	/// How the person changes a configuration option, with its current value.
	#[derive(Eq)]
	pub enum ConfigurationOptionControl(tag = "type") {
		/// A choice among values.
		Select(SelectControl) = "select",

		/// A switch.
		Boolean(BooleanControl) = "boolean",
	}
}

/// A setting of a session that the agent lets the person change, such as the
/// model or the mode (D-0040).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationOption {
	pub identifier: ConfigurationOptionIdentifier,

	/// The name of the option, for the person.
	pub name: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	pub category: ConfigurationOptionCategory,
	pub control: ConfigurationOptionControl,
}

/// The value of a select option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SelectValue {
	/// One of the values of the option's choices.
	pub value: String,
}

/// The value of a boolean option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BooleanValue {
	pub value: bool,
}

open_union! {
	/// A new value for a configuration option. Its type matches the option's
	/// control.
	#[derive(Eq)]
	pub enum ConfigurationOptionValue(tag = "type") {
		/// A value of a select option.
		Select(SelectValue) = "select",

		/// A value of a boolean option.
		Boolean(BooleanValue) = "boolean",
	}
}

/// The update of kind `session/configurationOptions`: replaces the list of
/// configuration options of the session whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationOptionsUpdate {
	pub session: SessionIdentifier,
	pub configuration_options: Vec<ConfigurationOption>,
}
