//! Sessions of a host that has not loaded its plugins yet (T-0173).

use super::support::AGENT;
use crate::agent::AgentRuntime;
use crate::agent::ListingOptions;
use crate::agent::SessionOptions;
use crate::agent::Sessions;
use crate::agent_status::AgentStatuses;
use crate::configuration::EnvironmentChanges;
use crate::configuration::SessionsConfiguration;
use crate::environment::CaptureOptions;
use crate::settings::HostSettings;
use std::collections::BTreeMap;

use crate::environment::HostEnvironment;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginOptions;
use crate::session_store::DATABASE_FILE_NAME;
use crate::session_store::SessionStore;
use crate::state::DEFAULT_PROFILE;
use crate::state::StateDirectory;
use jade_protocol::AgentIdentifier;
use jade_protocol::SessionCreateError;
use jade_protocol::SessionCreateParameters;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

#[tokio::test]
async fn loading_shows_the_sessions_and_holds_only_what_starts_an_agent() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let state = StateDirectory::open(directory.path().join("s")).expect("the state directory");
	let store =
		Arc::new(SessionStore::open(&state.profile(DEFAULT_PROFILE).join(DATABASE_FILE_NAME)).expect("the store"));
	let folders = state.session_folders(DEFAULT_PROFILE).expect("the folder of the profile");

	let settings = HostSettings::new(&SessionsConfiguration::default(), &BTreeMap::new());
	let sessions = Sessions::load(folders, SessionOptions::default(), settings, store).expect("the sessions load");

	let parameters =
		SessionCreateParameters { project: None, agent: AgentIdentifier::new(AGENT), model: None, mode: None };

	let mut creating = pin!(sessions.create(&parameters));

	assert_eq!(sessions.list().sessions, []);
	assert!(timeout(Duration::from_millis(50), &mut creating).await.is_err());

	// A session that waits for its agent is no work yet, so the host can still stop.
	assert!(sessions.work().is_idle());

	let environment = HostEnvironment::capture(
		&CaptureOptions { shell: Some("/nonexistent/shell".into()), ..CaptureOptions::default() },
		&EnvironmentChanges::default(),
	);

	let plugins = Arc::new(
		PluginHost::load_with_defaults(&[], None, PluginOptions::new(PluginLimits::default(), environment.clone()))
			.expect("the plugin host loads"),
	);

	let environment = Arc::new(environment);
	let statuses =
		AgentStatuses::new(Arc::clone(&plugins), Arc::clone(&environment), ListingOptions::new(state.listing()));

	sessions.run_agents_with(AgentRuntime { plugins, environment, statuses, access: None });

	let error = creating.await.expect_err("no plugin has the agent");

	assert!(matches!(error, SessionCreateError::AgentNotFound(_)), "{error:?}");
}
