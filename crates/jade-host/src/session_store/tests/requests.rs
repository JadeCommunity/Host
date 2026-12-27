//! The store keeps the asks of the agents and who answered them (D-0041).

use super::support::TestHost;
use super::support::TestSession;
use super::support::create_older_database;
use super::support::details;
use super::support::snapshot_of;
use super::support::turn;
use crate::session_store::Ask;
use crate::session_store::SessionFacts;
use crate::session_store::SessionPick;
use crate::session_store::SessionStore;
use crate::session_store::StoredSession;
use crate::session_store::database::StoreChange;
use crate::socket::DEFAULT_RETENTION;
use jade_protocol::Answerer;
use jade_protocol::PermissionContent;
use jade_protocol::PermissionOption;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::ProposedText;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use std::path::PathBuf;
use std::sync::Arc;

fn request(status: PermissionRequestStatus, answered_by: Option<&str>) -> PermissionRequest {
	let allow = PermissionOptionIdentifier::new("allow");
	let answered = answered_by.is_some();

	return PermissionRequest {
		identifier: PermissionRequestIdentifier::new("request"),
		tool_call: None,
		title: "Run a command".to_owned(),
		detail: None,
		characters_left_out: None,
		content: Vec::new(),
		options: vec![PermissionOption {
			identifier: allow.clone(),
			name: "Allow".to_owned(),
			kind: PermissionOptionKind::AllowOnce,
			characters_left_out: None,
		}],
		status,
		selected_option: answered.then_some(allow),
		answered_by: answered_by.map(|name| return Answerer { name: Some(name.to_owned()) }),
	};
}

fn ask(session: &str, status: PermissionRequestStatus, answered_by: Option<&str>) -> Update {
	return Ask::Permission(request(status, answered_by)).update(&SessionIdentifier::new(session));
}

/// The asks that `store` keeps for `session`.
fn kept(store: &SessionStore, session: &str) -> Vec<Ask> {
	return store.cache(&SessionIdentifier::new(session)).expect("the cache reads").requests;
}

#[tokio::test]
async fn a_request_that_waited_when_the_host_stopped_is_cancelled_after_the_restart() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("stopped");

	session.publish(&turn("stopped", TurnState::Running));
	session.publish(&ask("stopped", PermissionRequestStatus::Pending, None));

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);
	let payload: Update = serde_json::from_str(restored.snapshot().payload.text()).expect("the snapshot decodes");
	let snapshot = snapshot_of(&payload);

	assert_eq!(snapshot.permission_requests, []);
	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert_eq!(kept(&store, "stopped"), [Ask::Permission(request(PermissionRequestStatus::Cancelled, None))]);
}

#[tokio::test]
async fn a_request_loses_what_it_approves_when_it_no_longer_waits() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("waits");

	let waiting = Ask::Permission(PermissionRequest {
		detail: Some("Notes the date".to_owned()),
		characters_left_out: Some(4),
		content: vec![PermissionContent::Plan(ProposedText { text: "Read".to_owned(), characters_left_out: None })],
		..request(PermissionRequestStatus::Pending, None)
	});

	session.publish(&turn("waits", TurnState::Running));
	session.publish(&waiting.update(&SessionIdentifier::new("waits")));

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));

	assert_eq!(kept(&store, "waits"), [waiting]);

	let stored = store.sessions().expect("the sessions read").remove(0);

	// The host reads what it kept of a session when somebody needs it, and then cancels what waited.
	TestSession::restore(&store, stored).snapshot();

	let cancelled = Ask::Permission(PermissionRequest {
		detail: Some("Notes the date".to_owned()),
		characters_left_out: Some(4),
		..request(PermissionRequestStatus::Cancelled, None)
	});

	assert_eq!(kept(&store, "waits"), [cancelled]);
}

#[tokio::test]
async fn who_answered_a_request_stays_after_the_log_drops_its_updates() {
	let host = TestHost::new(1);
	let session = host.create("answered");

	session.publish(&turn("answered", TurnState::Running));
	session.publish(&ask("answered", PermissionRequestStatus::Pending, None));
	session.publish(&ask("answered", PermissionRequestStatus::Answered, Some("A")));
	session.publish(&turn("answered", TurnState::Idle));

	let stored = host.store.cache(&SessionIdentifier::new("answered")).expect("the cache reads");

	assert!(stored.updates.is_empty(), "the log keeps no update that the cache misses: {:?}", stored.updates);
	assert_eq!(stored.requests, [Ask::Permission(request(PermissionRequestStatus::Answered, Some("A")))]);
}

#[test]
fn a_database_of_version_3_gains_the_requests() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, 3);

	let store = SessionStore::open(&path).expect("the store migrates");
	let session = StoredSession {
		details: details("old"),
		plugin: "scripted".to_owned(),
		folder: PathBuf::from("/"),
		sequence: 0,
		pick: SessionPick::default(),
		assignments: Vec::new(),
		deleted: Vec::new(),
		facts: SessionFacts::default(),
	};

	let answered = Ask::Permission(request(PermissionRequestStatus::Answered, Some("A")));

	let change = StoreChange { requests: vec![(0, &answered)], ..StoreChange::default() };

	store.insert(&session).expect("the session is added");
	store.write(&session.details.identifier, &change).expect("the request is saved");

	assert_eq!(kept(&store, "old"), [answered]);
}
