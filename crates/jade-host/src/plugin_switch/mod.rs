//! `plugin/switch`: a person turns a plugin off and on again, also a default
//! one (D-0027, T-0246).
//!
//! The settings keep the choice, because it is resolved as they are: the configuration
//! file wins, then what a client chose. [`PluginSwitches`] does what follows from it. A
//! plugin that is off stays loaded, so that turning it on needs no restart of the host,
//! and it has no instance, no agent and no detection.

use crate::agent::Sessions;
use crate::agent_status::AgentStatuses;
use crate::changes::Changes;
use crate::plugin::PluginHost;
use crate::session_store::RequestFailure;
use crate::settings::AllSettings;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::PluginSettings;
use jade_protocol::PluginSwitchError;
use jade_protocol::PluginSwitchParameters;
use jade_protocol::SettingSource;
use jade_protocol::method::PluginSwitch;
use jade_protocol::method::reason::PluginNotFound;
use jade_protocol::method::reason::SessionsWorking;
use jade_protocol::method::reason::SettingSetInFile;
use std::sync::Arc;
use tokio::sync::Mutex;

/// The key of the switch under `[plugins.<identifier>]` in the configuration file.
const FILE_KEY: &str = "enabled";

/// Turns the plugins of a host off and on.
pub struct PluginSwitches {
	pub plugins: Arc<PluginHost>,
	pub settings: Arc<AllSettings>,
	pub sessions: Sessions,
	pub statuses: AgentStatuses,
	pub changes: Changes,

	/// Held until a plugin is as somebody asked, so that turning it on waits until all of
	/// it ended, and of two clients the second finds what the first one did.
	pub changing: Mutex<()>,
}

impl PluginSwitches {
	/// Does what `plugin/switch` says.
	///
	/// # Errors
	///
	/// Fails when no loaded plugin has the identifier, when the configuration file says
	/// whether the plugin is on, when sessions of the plugin work or wait for the person and
	/// nobody agreed to end that, and when the database cannot be written.
	pub async fn switch(
		&self,
		parameters: PluginSwitchParameters,
	) -> Result<PluginSettings, RequestFailure<PluginSwitchError>> {
		let PluginSwitchParameters { plugin: identifier, enabled, ends_work } = parameters;

		let _changing = self.changing.lock().await;

		let Some(plugin) = self.plugins.plugin(identifier.as_str()) else {
			return Err(RequestFailure::rejected(PluginNotFound { plugin: identifier }));
		};

		if plugin.settings().switch().source == SettingSource::File {
			return Err(RequestFailure::rejected(SettingSetInFile { plugin: identifier, key: FILE_KEY.to_owned() }));
		}

		let changes = plugin.is_on() != enabled;

		if changes && !enabled && !ends_work {
			let sessions = self.sessions.work_of(identifier.as_str());

			if !sessions.is_idle() {
				return Err(RequestFailure::rejected(SessionsWorking { sessions }));
			}
		}

		let settings = self.settings.switch(plugin, enabled)?;

		if !changes {
			return Ok(settings);
		}

		if enabled {
			self.changes.plugin_on(identifier.as_str());
			self.statuses.refresh_plugin(identifier.as_str()).await;

			return Ok(settings);
		}

		// First, so that every client sees at once that the sessions take nothing more.
		self.statuses.plugin_off(identifier.as_str());
		self.changes.plugin_off(identifier.as_str());
		self.sessions.end_plugin(identifier.as_str()).await;
		plugin.unload().await;

		return Ok(settings);
	}
}

/// Adds `plugin/switch` to `router`.
#[must_use]
pub fn add_plugin_methods(router: Router, switches: &Arc<PluginSwitches>) -> Router {
	return add_method::<PluginSwitch, _, _, _, _>(router, switches, |switches, parameters| {
		return async move { return switches.switch(parameters).await };
	});
}

#[cfg(test)]
mod tests;
