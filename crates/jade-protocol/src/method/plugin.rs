use super::Method;
use super::error::method_error;
use crate::PluginIdentifier;
use crate::PluginSettings;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// `plugin/switch`: turns a plugin off or on again, and returns its
/// settings (T-0246). The host keeps the choice.
///
/// Turning it off ends its agents and what else runs of it, and returns once they
/// ended. A turn that ran ends as cancelled, and the queue of its session pauses. The
/// agents of the plugin have the state `pluginOff` from then on. Turning it on
/// looks for the agents again before it returns, and starts none.
///
/// A plugin that is that way already stays so, and the method succeeds.
#[derive(Debug, Clone, Copy)]
pub struct PluginSwitch;

impl Method for PluginSwitch {
	const NAME: &'static str = "plugin/switch";
	const CHANGES_STATE: bool = true;

	type Parameters = PluginSwitchParameters;
	type Result = PluginSettings;
	type Error = PluginSwitchError;
}

/// The parameters of `plugin/switch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginSwitchParameters {
	pub plugin: PluginIdentifier,
	pub enabled: bool,

	/// Whether the person agreed to end the work of the sessions of the plugin.
	/// Without it, the method fails with `sessionsWorking` while there is some, and
	/// changes nothing.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub ends_work: bool,
}

method_error! {
	/// The errors of `plugin/switch`. With `settingSetInFile`, the key is `enabled`.
	pub enum PluginSwitchError {
		PluginNotFound,
		SettingSetInFile,
		SessionsWorking,
	}
}
