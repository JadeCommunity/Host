//! `host/status`: what the host is doing (T-0045).
//!
//! The host starts once and does not reload, so it builds the answer when it
//! has loaded its plugins, and only looks at its sessions and at which plugins are off
//! for each request.

use crate::environment::HostEnvironment;
use crate::plugin::PluginHost;
use crate::socket::Router;
use crate::socket::encode;
use crate::state::StateDirectory;
use jade_protocol::FailedPlugin;
use jade_protocol::HostSessions;
use jade_protocol::HostStatusResult;
use jade_protocol::LoadedPlugin;
use jade_protocol::PluginIdentifier;
use jade_protocol::method::HostStatus;
use jade_protocol::method::Method;
use std::path::Path;
use std::sync::Arc;

/// What the answer of `host/status` is made from.
#[derive(Clone, Copy)]
pub struct StatusSources<'a> {
	/// The version of the program that runs the host.
	pub version: &'a str,

	/// The state directory the host opened.
	pub state_directory: &'a StateDirectory,

	/// The socket the host listens on.
	pub socket: &'a Path,

	/// The plugins the host loaded, after it read their settings from the
	/// configuration.
	pub plugins: &'a PluginHost,

	/// The environment the host captured at start (D-0043).
	pub environment: &'a HostEnvironment,
}

/// Builds the answer of `host/status`, without the work of the sessions, which
/// [`add_host_status`] adds.
///
/// A plugin that did not load shows under its identifier when its manifest
/// was read, and under where it came from otherwise. The problems of the
/// configuration are the ones that [`PluginHost::configure`] found.
#[must_use]
pub fn host_status(sources: &StatusSources<'_>) -> HostStatusResult {
	let failed_plugins = sources
		.plugins
		.failures()
		.iter()
		.map(|failure| {
			return FailedPlugin {
				plugin: failure.identifier.clone().unwrap_or_else(|| return failure.origin.to_string()),
				reason: failure.error.to_string(),
			};
		})
		.collect();

	let configuration_problems = sources.plugins.settings_problems().iter().map(ToString::to_string).collect();

	let environment_problem = sources.environment.fallback().map(ToString::to_string);

	return HostStatusResult {
		version: sources.version.to_owned(),
		state_directory: sources.state_directory.path().display().to_string(),
		socket: sources.socket.display().to_string(),
		loaded_plugins: loaded_plugins(sources.plugins),
		failed_plugins,
		configuration_problems,
		environment_captured: environment_problem.is_none(),
		environment_problem,
		sessions: None,
	};
}

/// The plugins that loaded, and which of them are off now.
fn loaded_plugins(plugins: &PluginHost) -> Vec<LoadedPlugin> {
	return plugins
		.plugins()
		.map(|plugin| {
			let manifest = plugin.manifest();

			return LoadedPlugin {
				identifier: PluginIdentifier::new(manifest.identifier.as_str()),
				version: manifest.version.to_string(),
				off: !plugin.is_on(),
			};
		})
		.collect();
}

/// Adds `host/status` to `router`, answering with `status`, and with which of
/// `plugins` are off and what `sessions` returns at the time of the request.
#[must_use]
pub fn add_host_status(
	router: Router,
	status: HostStatusResult,
	plugins: Arc<PluginHost>,
	sessions: impl Fn() -> HostSessions + Send + Sync + 'static,
) -> Router {
	return router.query(HostStatus::NAME, move |_parameters| {
		let status =
			HostStatusResult { sessions: Some(sessions()), loaded_plugins: loaded_plugins(&plugins), ..status.clone() };

		return async move { return encode(&status) };
	});
}

#[cfg(test)]
mod tests;
