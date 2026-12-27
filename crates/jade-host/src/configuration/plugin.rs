use serde::Deserialize;
use std::collections::BTreeMap;

/// What the configuration file says about one plugin, under
/// `[plugins.<identifier>]` (D-0085).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginConfiguration {
	/// Whether the plugin is on. It wins over what a client chose, and without it the
	/// client decides (T-0246).
	pub enabled: Option<bool>,

	/// The value of each setting the person wants to change, by key. The plugin's
	/// manifest decides which keys exist and what type their values have, so the
	/// file keeps them as they are until the host checks them.
	#[serde(default)]
	pub settings: BTreeMap<String, toml::Value>,
}
