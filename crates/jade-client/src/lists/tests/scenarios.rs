//! The scenarios of T-0041, with a client and a host that publishes recorded
//! lists and updates.

use super::support::AGENT_INSTALLED;
use super::support::INDEX_SNAPSHOT;
use super::support::ListHost;
use super::support::PROJECT_ADDED;
use super::support::PROJECT_REMOVED;
use super::support::SESSION_ACTIVE;
use super::support::SESSION_NEW;
use super::support::SESSION_REMOVED;
use super::support::SESSION_SETTLED;
use super::support::SESSION_WAITING;
use super::support::SESSION_WORKING;
use super::support::SETTINGS_CHANGED;
use super::support::until;
use crate::Client;
use crate::ListStatus;
use crate::ProfileLists;
use crate::connection::tests::support::Harness;
use crate::connection::tests::support::TestResult;
use crate::connection::tests::support::wait_until_connected;
use crate::connection::tests::support::wait_until_reconnecting;
use crate::connection::tests::support::within;
use jade_protocol::Agent;
use jade_protocol::AgentState;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProtocolVersion;
use jade_protocol::Session;
use jade_protocol::SessionState;
use jade_protocol::SettingControl;
use jade_protocol::SettingSource;
use jade_protocol::VersionRange;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::select;
use tokio::time::sleep;

/// A host that serves the recorded lists, and a client whose lists took them.
async fn ready() -> Result<(Harness, ListHost, Client, ProfileLists), Box<dyn std::error::Error>> {
	let harness = Harness::new()?;
	let mut host = ListHost::recorded(1024)?;
	host.serve(&harness.state_directory)?;

	let client = Client::start(harness.direct());
	let lists = ProfileLists::start(&client);

	until(&lists.sessions, |listing| return listing.status == ListStatus::Ready).await?;
	until(&lists.agents, |listing| return listing.status == ListStatus::Ready).await?;
	until(&lists.projects, |listing| return listing.status == ListStatus::Ready).await?;
	until(&lists.settings, |listing| return listing.status == ListStatus::Ready).await?;

	return Ok((harness, host, client, lists));
}

fn state_of_first(entries: &[Session]) -> Option<SessionState> {
	return entries.first().map(|session| return session.state.clone());
}

#[tokio::test]
async fn lists_start_from_what_the_host_returns() -> TestResult {
	let (_harness, _host, _client, lists) = ready().await?;

	let sessions = lists.sessions.entries();
	assert_eq!(sessions.len(), 1);
	assert_eq!(sessions[0].identifier.as_str(), "session-1");
	assert_eq!(sessions[0].agent.to_string(), "claude-code");
	assert_eq!(sessions[0].project.as_ref().map(ProjectIdentifier::as_str), Some("project-1"));
	assert_eq!(sessions[0].title.as_deref(), Some("List the files"));
	assert_eq!(sessions[0].state, SessionState::Active);
	assert!(!sessions[0].waiting_for_person);

	let agents = lists.agents.entries();
	assert_eq!(
		agents.iter().map(|agent| return &agent.state).collect::<Vec<_>>(),
		[&AgentState::Missing, &AgentState::SignInRequired]
	);

	let projects = lists.projects.entries();
	assert_eq!(projects.len(), 1);
	assert_eq!(projects[0].name, "jade");

	return Ok(());
}

#[tokio::test]
async fn lists_show_a_turn_that_starts_and_ends() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.upsert(SESSION_WORKING)?;
	let listing = until(&lists.sessions, |listing| {
		return state_of_first(&listing.entries) == Some(SessionState::Working);
	})
	.await?;

	assert_eq!(listing.entries.len(), 1);

	host.sessions.upsert(SESSION_ACTIVE)?;
	until(&lists.sessions, |listing| return state_of_first(&listing.entries) == Some(SessionState::Active)).await?;

	return Ok(());
}

#[tokio::test]
async fn lists_show_a_new_session() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.upsert(SESSION_NEW)?;
	let listing = until(&lists.sessions, |listing| return listing.entries.len() == 2).await?;

	assert_eq!(listing.entries[1].identifier.as_str(), "session-2");
	assert_eq!(listing.entries[1].title, None);

	return Ok(());
}

#[tokio::test]
async fn lists_mark_a_session_that_waits_for_the_person() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.upsert(SESSION_WAITING)?;
	let listing = until(&lists.sessions, |listing| {
		return listing.entries.iter().any(|session| return session.waiting_for_person);
	})
	.await?;

	assert_eq!(listing.entries[0].state, SessionState::Active);

	return Ok(());
}

#[tokio::test]
async fn lists_show_a_settled_session() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.upsert(SESSION_SETTLED)?;
	until(&lists.sessions, |listing| return state_of_first(&listing.entries) == Some(SessionState::Settled)).await?;

	return Ok(());
}

#[tokio::test]
async fn lists_drop_a_session_that_leaves_the_index() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.remove(SESSION_REMOVED, "session")?;
	until(&lists.sessions, |listing| return listing.entries.is_empty()).await?;

	return Ok(());
}

#[tokio::test]
async fn lists_show_an_agent_that_is_installed() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	let missing: Agent = lists.agents.entries().remove(0);
	assert_eq!(missing.state, AgentState::Missing);
	assert_eq!(missing.version, None);

	host.agents.upsert(AGENT_INSTALLED)?;
	let listing = until(&lists.agents, |listing| {
		return listing
			.entries
			.first()
			.is_some_and(|agent| return agent.state == AgentState::Installed);
	})
	.await?;

	assert_eq!(listing.entries[0].version.as_deref(), Some("2.1.332"));
	assert_eq!(listing.entries.len(), 2);

	return Ok(());
}

#[tokio::test]
async fn lists_follow_the_projects() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.projects.upsert(PROJECT_ADDED)?;
	until(&lists.projects, |listing| return listing.entries.len() == 2).await?;

	host.projects.remove(PROJECT_REMOVED, "project")?;
	let listing = until(&lists.projects, |listing| return listing.entries.len() == 1).await?;

	assert_eq!(listing.entries[0].name, "rune");

	return Ok(());
}

#[tokio::test]
async fn lists_follow_the_settings_of_the_plugins() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	let plugins = lists.settings.entries();
	assert_eq!(plugins.iter().map(|plugin| return plugin.plugin.as_str()).collect::<Vec<_>>(), ["claude-code", "pi"]);

	host.settings.upsert(SETTINGS_CHANGED)?;
	let listing = until(&lists.settings, |listing| {
		return listing
			.entries
			.iter()
			.flat_map(|plugin| return &plugin.settings)
			.any(|setting| return setting.source == SettingSource::Profile);
	})
	.await?;

	assert_eq!(listing.entries.len(), 2, "the change replaced the settings of Pi");

	let variables = listing.entries[1]
		.settings
		.iter()
		.find(|setting| return setting.key == "environment")
		.map(|setting| return &setting.control);

	let Some(SettingControl::Variables(variables)) = variables else {
		return Err("Pi has no variables".into());
	};

	assert_eq!(variables.value.get("JADE_PROOF").map(String::as_str), Some("1"));

	return Ok(());
}

#[tokio::test]
async fn lists_replace_their_entries_with_a_snapshot() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	host.sessions.replace(INDEX_SNAPSHOT)?;
	let listing = until(&lists.sessions, |listing| {
		return listing
			.entries
			.first()
			.is_some_and(|session| return session.identifier.as_str() == "session-5");
	})
	.await?;

	assert_eq!(listing.entries.len(), 1);

	return Ok(());
}

#[tokio::test]
async fn lists_tell_a_reader_when_they_change() -> TestResult {
	let (_harness, host, _client, lists) = ready().await?;

	let mut receiver = lists.sessions.watch();
	receiver.mark_unchanged();

	host.sessions.upsert(SESSION_WORKING)?;
	within(receiver.changed()).await??;

	assert_eq!(state_of_first(&receiver.borrow().entries), Some(SessionState::Working));

	return Ok(());
}

#[tokio::test]
async fn lists_continue_after_a_reconnect_to_the_same_run() -> TestResult {
	let harness = Harness::new()?;
	let mut host = ListHost::recorded(1024)?;
	host.serve(&harness.state_directory)?;

	let proxy = harness.proxy()?;
	let client = Client::start(harness.through_proxy());
	let lists = ProfileLists::start(&client);

	until(&lists.sessions, |listing| return listing.status == ListStatus::Ready).await?;

	proxy.sever();
	wait_until_reconnecting(&client).await?;

	host.sessions.upsert(SESSION_WORKING)?;
	host.sessions.upsert(SESSION_NEW)?;

	wait_until_connected(&client).await?;
	let listing = until(&lists.sessions, |listing| return listing.entries.len() == 2).await?;

	assert_eq!(state_of_first(&listing.entries), Some(SessionState::Working));
	assert_eq!(
		host.sessions.requests.load(Ordering::SeqCst),
		1,
		"the list continues from the updates it missed, and does not load again"
	);

	return Ok(());
}

#[tokio::test]
async fn lists_start_again_after_a_gap() -> TestResult {
	let harness = Harness::new()?;

	// The topics keep one update, so a client that was away asks for a
	// sequence number that the host no longer has, and gets nothing for the
	// updates it missed.
	let mut host = ListHost::recorded(1)?;
	host.serve(&harness.state_directory)?;

	let proxy = harness.proxy()?;
	let client = Client::start(harness.through_proxy());
	let lists = ProfileLists::start(&client);

	until(&lists.sessions, |listing| return listing.status == ListStatus::Ready).await?;

	proxy.refuse_new_connections(true);
	proxy.sever();
	wait_until_reconnecting(&client).await?;

	host.sessions.upsert(SESSION_NEW)?;
	host.sessions.upsert(SESSION_WORKING)?;
	host.sessions.upsert(SESSION_ACTIVE)?;

	proxy.refuse_new_connections(false);
	wait_until_connected(&client).await?;

	// The list is at 3, and the next update that reaches it is 7 or later. The
	// client subscribes again after the host refused its sequence number, and
	// a subscription without one gets only the updates that follow it, so the
	// host publishes until the list shows one.
	let waiting = until(&lists.sessions, |listing| {
		return listing.status == ListStatus::Ready && state_of_first(&listing.entries) == Some(SessionState::Settled);
	});

	tokio::pin!(waiting);

	let listing = loop {
		select! {
			listing = &mut waiting => break listing?,
			() = sleep(Duration::from_millis(10)) => host.sessions.upsert(SESSION_SETTLED)?,
		}
	};

	assert_eq!(listing.entries.len(), 2, "the list took the session that it missed");
	assert_eq!(host.sessions.requests.load(Ordering::SeqCst), 2, "the list was loaded again");

	return Ok(());
}

#[tokio::test]
async fn lists_are_replaced_after_the_host_restarts() -> TestResult {
	let harness = Harness::new()?;
	let mut host = ListHost::recorded(1024)?;
	host.serve(&harness.state_directory)?;

	let client = Client::start(harness.direct());
	let lists = ProfileLists::start(&client);

	until(&lists.sessions, |listing| return listing.status == ListStatus::Ready).await?;
	until(&lists.agents, |listing| return listing.status == ListStatus::Ready).await?;
	until(&lists.projects, |listing| return listing.status == ListStatus::Ready).await?;

	host.stop().await;
	wait_until_reconnecting(&client).await?;

	let mut restarted = ListHost::recorded_after_restart()?;
	assert_ne!(restarted.run, host.run, "a host that starts again has a new run");

	restarted.serve(&harness.state_directory)?;

	let sessions = until(&lists.sessions, |listing| {
		return listing.status == ListStatus::Ready
			&& listing.entries.len() == 1
			&& listing.entries[0].identifier.as_str() == "session-9";
	})
	.await?;

	assert_eq!(sessions.entries[0].state, SessionState::Working);

	let agents = until(&lists.agents, |listing| {
		return listing.entries.len() == 1 && listing.status == ListStatus::Ready;
	})
	.await?;

	assert_eq!(agents.entries[0].state, AgentState::Installed);

	let projects = until(&lists.projects, |listing| {
		return listing.entries.len() == 1 && listing.status == ListStatus::Ready;
	})
	.await?;

	assert_eq!(projects.entries[0].identifier.as_str(), "project-9");

	return Ok(());
}

#[tokio::test]
async fn lists_fail_when_the_host_speaks_no_common_version() -> TestResult {
	let harness = Harness::new()?;
	let mut host = ListHost::recorded(1024)?;
	host.serve(&harness.state_directory)?;

	let newer = VersionRange { minimum: ProtocolVersion(3), maximum: ProtocolVersion(4) };
	let mut configuration = harness.direct();
	configuration.versions = newer;

	let client = Client::start(configuration);
	let lists = ProfileLists::start(&client);

	let listing = until(&lists.sessions, |listing| return matches!(listing.status, ListStatus::Failed(_))).await?;

	assert_eq!(listing.entries, []);

	return Ok(());
}
