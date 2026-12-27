use super::support::TestHost;
use super::support::TestSession;
use super::support::chunk;
use super::support::create_older_database;
use super::support::details;
use super::support::messages;
use super::support::snapshot_of;
use super::support::turn;
use crate::session_store::SessionFacts;
use crate::session_store::SessionPick;
use crate::session_store::SessionStore;
use crate::session_store::Stage;
use crate::session_store::StoredImage;
use crate::session_store::StoredProject;
use crate::session_store::StoredSession;
use crate::session_store::StoredWorktree;
use crate::session_store::database::StoreChange;
use crate::socket::DEFAULT_RETENTION;
use jade_protocol::ImageIdentifier;
use jade_protocol::ImageMediaType;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectWorktrees;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::SessionWorktree;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::WorktreeState;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The database of a host from before sessions without a project (T-0147), as
/// `sqlite3 .dump` writes it. The host of commit b78ecec made it: two projects
/// with a session each, and one settled.
const VERSION_5: &str = include_str!("fixtures/version-5.sql");

fn reply(text: &str) -> Vec<(String, String)> {
	return vec![("reply".to_owned(), text.to_owned())];
}

#[tokio::test]
async fn folders_of_the_projects_and_of_the_sessions_come_once_each() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let project = |identifier: &str, folder: &str| {
		return StoredProject {
			identifier: ProjectIdentifier::new(identifier),
			name: identifier.to_owned(),
			folder: PathBuf::from(folder),
			created_at: details("one").created_at,
			icon: None,
			color: None,
			worktrees: ProjectWorktrees::default(),
		};
	};

	assert_eq!(host.store.folders().expect("the folders"), [] as [PathBuf; 0]);

	host.create("one");
	host.create("two");

	let of_sessions = host.store.folders().expect("the folders");
	let [folder] = of_sessions.as_slice() else {
		panic!("both sessions have the same folder: {of_sessions:?}");
	};

	host.store
		.insert_project(&project("same", &folder.to_string_lossy()))
		.expect("a project");
	host.store.insert_project(&project("other", "/other")).expect("a project");

	let mut expected = vec![folder.clone(), PathBuf::from("/other")];
	expected.sort();

	assert_eq!(host.store.folders().expect("the folders"), expected);
}

/// What Jade made stays known, because only the row says so.
#[tokio::test]
async fn worktrees_are_folders_of_their_session_and_outlive_it() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = SessionIdentifier::new("one");

	let worktree = SessionWorktree {
		repository: "/work/host".to_owned(),
		folder: "/work/Worktrees/host/fix".to_owned(),
		branch: Some("fix".to_owned()),
		made_by_jade: true,
		state: WorktreeState::Making,
		incomplete: false,
	};
	let place = PathBuf::from(&worktree.folder);
	let created = Session { worktrees: vec![worktree.clone()], ..details("one") };

	let _session = TestSession::create(&host.store, &host.index, created.clone());

	let stored = host.store.worktrees(&session).expect("the worktrees read");
	let listed = host.store.sessions().expect("the sessions read");
	let expected = StoredWorktree { position: 0, worktree, begun: false, told: false };

	assert_eq!(stored, std::slice::from_ref(&expected));
	assert_eq!(listed[0].details, created);
	assert!(host.store.folders().expect("the folders").contains(&place));

	let begun = StoredWorktree { begun: true, ..expected };
	assert!(host.store.save_worktree(&session, &begun).expect("the worktree is saved"));

	let project = created.project.expect("the session has a project");
	host.store.delete_project_sessions(&project).expect("the sessions are deleted");

	assert_eq!(host.store.worktrees(&session).expect("the worktrees read"), [begun]);
	assert!(!host.store.folders().expect("the folders").contains(&place));
}

#[tokio::test]
async fn streamed_chunks_are_merged_into_their_message_when_it_ends() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("stream");
	let identifier = SessionIdentifier::new("stream");

	session.publish(&turn("stream", TurnState::Running));
	session.publish(&chunk("stream", "reply", "Hel"));
	session.publish(&chunk("stream", "reply", "lo"));
	session.publish(&chunk("stream", "reply", " there"));

	let streaming = host.store.cache(&identifier).expect("the cache reads");

	session.publish(&turn("stream", TurnState::Idle));

	let ended = host.store.cache(&identifier).expect("the cache reads");

	assert_eq!(messages(&streaming.transcript), reply("Hel"));
	assert_eq!(streaming.updates.len(), 2, "the log holds the chunks that the cache does not reflect");
	assert_eq!(messages(&ended.transcript), reply("Hello there"));
	assert!(ended.updates.is_empty(), "{:?}", ended.updates);
}

#[tokio::test]
async fn a_cache_that_missed_the_end_of_a_message_takes_it_from_the_log() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("crash");

	session.publish(&turn("crash", TurnState::Running));
	session.publish(&chunk("crash", "reply", "Hel"));
	session.publish(&chunk("crash", "reply", "lo"));

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);
	let snapshot = restored.snapshot();
	let payload: Update = serde_json::from_str(snapshot.payload.text()).expect("the snapshot decodes");
	let restored = snapshot_of(&payload);

	assert_eq!(snapshot.sequence, 3);
	assert_eq!(messages(&restored.transcript), reply("Hello"));
	assert_eq!(restored.turn.state, TurnState::Idle);
	assert_eq!(restored.turn.stop_reason, Some(StopReason::HostStopped), "the host stopped during the turn");
}

/// One read fails, as after an error of the disk, and every later one works.
#[tokio::test]
async fn a_read_that_fails_changes_nothing_in_the_database() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let identifier = SessionIdentifier::new("read");
	let session = host.create("read");

	session.publish(&turn("read", TurnState::Running));

	for number in 0..3 {
		session.publish(&chunk("read", &format!("message-{number}"), "text"));
	}

	session.publish(&turn("read", TurnState::Idle));

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let sequence = stored.sequence;
	let restored = TestSession::restore(&store, stored);
	let before = store.cache(&identifier).expect("the cache reads");
	let database = rusqlite::Connection::open(host.database()).expect("the database opens");

	// The writes work, so an empty conversation would take the place of the one that is there.
	database
		.execute_batch("ALTER TABLE queued_prompts RENAME COLUMN senders TO hidden")
		.expect("the reads fail from now on");

	let error = restored.read().expect_err("the session cannot be read");

	assert!(error.to_string().starts_with("the host could not read the session \"read\""), "{error}");

	restored.publish(&chunk("read", "new", "a new message"));
	restored.publish(&turn("read", TurnState::Running));

	database
		.execute_batch("ALTER TABLE queued_prompts RENAME COLUMN hidden TO senders")
		.expect("the reads work again");

	let after = store.cache(&identifier).expect("the cache reads");

	assert_eq!(after.transcript, before.transcript);
	assert_eq!(after.extras, before.extras);
	assert!(after.updates.is_empty(), "{:?}", after.updates);

	// The same session reads now, and goes on after what it had.
	assert_eq!(restored.snapshot().sequence, sequence);

	restored.publish(&chunk("read", "new", "a new message"));

	let transcript = store.cache(&identifier).expect("the cache reads").transcript;
	let identifiers: Vec<_> = messages(&transcript).into_iter().map(|(message, _)| return message).collect();

	assert_eq!(identifiers, ["message-0", "message-1", "message-2", "new"]);
}

/// The host takes the end of a message from the log, and cannot save what it made of
/// it. The next write lets the log go, so it has to have the message.
#[tokio::test]
async fn what_a_read_could_not_save_goes_with_the_next_write() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let identifier = SessionIdentifier::new("crash");
	let session = host.create("crash");

	session.publish(&turn("crash", TurnState::Running));
	session.publish(&chunk("crash", "reply", "Hel"));
	session.publish(&chunk("crash", "reply", "lo"));

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);
	let database = rusqlite::Connection::open(host.database()).expect("the database opens");

	database
		.execute_batch("CREATE TRIGGER failing BEFORE UPDATE ON caches BEGIN SELECT RAISE(ABORT, 'a test'); END")
		.expect("the writes fail from now on");

	restored.snapshot();
	database.execute_batch("DROP TRIGGER failing").expect("the writes work again");
	restored.publish(&turn("crash", TurnState::Running));

	let cache = store.cache(&identifier).expect("the cache reads");

	assert_eq!(messages(&cache.transcript), reply("Hello"));
	assert!(cache.updates.is_empty(), "{:?}", cache.updates);
}

#[tokio::test]
async fn a_session_stored_before_turn_times_loads_without_them() {
	let host = TestHost::new(DEFAULT_RETENTION);
	host.create("old");

	// What a host wrote before it kept turn times: extras without them, and a
	// turn without times in the log.
	let connection = rusqlite::Connection::open(host.database()).expect("the database opens");

	let extras: String = connection
		.query_row("SELECT extras FROM caches WHERE session = 'old'", [], |row| return row.get(0))
		.expect("the extras read");

	let mut extras: serde_json::Value = serde_json::from_str(&extras).expect("the extras decode");

	extras
		.as_object_mut()
		.and_then(|extras| return extras.remove("turnTimes"))
		.expect("this host keeps turn times");

	connection
		.execute("UPDATE caches SET extras = ?1 WHERE session = 'old'", [extras.to_string()])
		.expect("the extras are written");

	connection
		.execute(
			"INSERT INTO updates (session, sequence, payload) VALUES ('old', 1, ?1)",
			[r#"{"kind":"session/turn","session":"old","state":"running"}"#],
		)
		.expect("the update is written");

	drop(connection);

	let store = Arc::new(SessionStore::open(&host.database()).expect("the store opens again"));
	let stored = store.sessions().expect("the sessions read").remove(0);
	let restored = TestSession::restore(&store, stored);
	let payload: Update = serde_json::from_str(restored.snapshot().payload.text()).expect("the snapshot decodes");
	let snapshot = snapshot_of(&payload);

	assert_eq!(snapshot.details.error, None, "the store reads");
	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped), "the turn of the log ran");
	assert_eq!(snapshot.turn_times, []);
}

#[test]
fn an_older_database_keeps_the_project_and_the_transcript_of_every_session() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	let older = rusqlite::Connection::open(&path).expect("the database opens");
	older.execute_batch(VERSION_5).expect("the older database is written");
	drop(older);

	let store = SessionStore::open(&path).expect("the store migrates");
	let sessions = store.sessions().expect("the sessions read");

	let found: Vec<_> = sessions
		.iter()
		.map(|session| {
			let details = &session.details;
			let project = details.project.as_ref().map(ProjectIdentifier::as_str);

			return (details.identifier.as_str(), project, details.state.clone(), session.sequence);
		})
		.collect();

	assert_eq!(
		found,
		[
			("79a56f9dee6e6659866462f7d30fc93f", Some("bc636df56bc0a327caa4065633de84cb"), SessionState::Settled, 5),
			("6e148f81e928203d63ad8f898ce9db5b", Some("e234d02ea7182ddd0a5c7ea2f487155f"), SessionState::Active, 5),
		]
	);

	for session in &sessions {
		let cache = store.cache(&session.details.identifier).expect("the cache reads");
		let texts: Vec<_> = messages(&cache.transcript).into_iter().map(|(_, text)| return text).collect();

		assert_eq!(texts, ["Work"], "the transcript stays");
		assert_eq!(cache.extras.turn_times.len(), 1, "the rest of the cache stays");
	}

	assert!(sessions.iter().all(|session| return session.details.parent.is_none()), "a person started each one");

	let session = &sessions[0].details.identifier;
	let image = StoredImage {
		identifier: ImageIdentifier::new("image"),
		media_type: ImageMediaType::Png,
		bytes: vec![1, 2, 3],
	};

	let change = StoreChange { images: std::slice::from_ref(&image), ..StoreChange::default() };
	store.write(session, &change).expect("an older session takes an image");

	assert_eq!(store.image(session, &image.identifier).expect("the image reads"), Some(image));

	// The migrated database takes a session without a project that another one started, and removing a project does not
	// reach it.
	let without = StoredSession {
		details: Session { project: None, parent: Some(session.clone()), ..details("without") },
		plugin: "scripted".to_owned(),
		folder: "/tmp".into(),
		sequence: 0,
		pick: SessionPick::default(),
		assignments: Vec::new(),
		facts: SessionFacts::default(),
	};

	store.insert(&without).expect("the session is written");
	drop(store);

	let store = SessionStore::open(&path).expect("the store opens again");
	let removed = ProjectIdentifier::new("bc636df56bc0a327caa4065633de84cb");
	let count = store.delete_project_sessions(&removed).expect("the sessions are deleted");

	let sessions_left = store.sessions().expect("the sessions read");
	let parents: Vec<_> = sessions_left
		.iter()
		.filter_map(|session| return session.details.parent.clone())
		.collect();
	let left: Vec<_> = sessions_left
		.into_iter()
		.map(|session| return session.details.project)
		.collect();

	assert_eq!(count, 1);
	assert_eq!(left.len(), 2);
	assert_eq!(parents, std::slice::from_ref(session));
	assert!(left.contains(&None), "{left:?}");
	assert!(left.contains(&Some(ProjectIdentifier::new("e234d02ea7182ddd0a5c7ea2f487155f"))), "{left:?}");
}

#[tokio::test]
async fn the_index_keeps_the_details_of_a_session() {
	let host = TestHost::new(DEFAULT_RETENTION);
	let session = host.create("details");

	session.publish(&Update::SessionDetails(SessionDetailsUpdate {
		session: SessionIdentifier::new("details"),
		agent_session: None,
		title: Some("A title".to_owned()),
		state: Some(SessionState::Settled),
		waiting_for_person: Some(true),
		settles_after_turn: Some(true),
		queue_paused: None,
		woken_too_often: None,
		error: None,
		updated_at: Some(jade_protocol::Timestamp(5)),
		lines_added: None,
		lines_removed: None,
		worktrees: None,
	}));

	let stored = host.store.sessions().expect("the sessions read");

	let mut expected = details("details");
	expected.title = Some("A title".to_owned());
	expected.state = SessionState::Settled;
	expected.updated_at = jade_protocol::Timestamp(5);
	expected.settles_after_turn = true;

	assert_eq!(stored.len(), 1);
	assert_eq!(stored[0].details, expected, "the next host settles what was to settle");
	assert_eq!(stored[0].sequence, 1);
	assert_eq!(host.index.list().sessions[0].title.as_deref(), Some("A title"));
}

#[test]
fn a_database_of_a_newer_host_is_refused() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	let connection = rusqlite::Connection::open(&path).expect("the file opens");
	connection.pragma_update(None, "user_version", 99).expect("the version is set");
	drop(connection);

	let error = SessionStore::open(&path).err().expect("the store refuses the file");

	assert!(error.to_string().contains("version 99"), "{error}");
}

#[test]
fn a_database_of_version_4_gains_the_settings() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, 4);

	let store = SessionStore::open(&path).expect("the store migrates");
	let program = toml::Value::String("/opt/pi".to_owned());

	store.set_setting("pi", "program", &program).expect("the value is kept");

	assert_eq!(store.plugin_settings("pi").expect("the values read").len(), 1);
}

/// The marks of T-0200 say of each session what its parent asked for last and what it
/// heard. What it did not hear becomes open work.
#[test]
fn work_that_is_open_in_a_database_of_version_12_stays_open() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, 12);

	let connection = Connection::open(&path).expect("the file opens");

	for (session, parent, asked, reported) in [
		("parent", None, None, None),
		("heard", Some("parent"), Some("brief"), Some("brief")),
		("waited", Some("parent"), Some("brief"), None),
		("unsaved", Some("parent"), Some("second"), Some("brief")),
	] {
		connection
			.execute(
				"INSERT INTO sessions
					(identifier, agent, plugin, folder, state, created_at, updated_at, parent, asked_turn, reported_turn)
				VALUES (?1, 'scripted', 'scripted', x'2f', 'active', 1, 1, ?2, ?3, ?4)",
				params![session, parent, asked, reported],
			)
			.expect("the session is written");
	}

	// The report of another session woke it after its brief.
	let turns = json!({ "turnTimes": [{ "prompt": "brief", "startedAt": 1 }, { "prompt": "report", "startedAt": 2 }] });

	connection
		.execute("INSERT INTO caches (session, sequence, extras) VALUES ('waited', 0, ?1)", [turns.to_string()])
		.expect("the cache is written");

	drop(connection);

	let store = SessionStore::open(&path).expect("the store migrates");
	let sessions = store.sessions().expect("the sessions read");

	let open: Vec<_> = sessions
		.iter()
		.flat_map(|session| return session.assignments.iter().map(move |work| return (session, work)))
		.map(|(session, work)| {
			return (
				session.details.identifier.as_str(),
				work.first_turn.as_str(),
				work.last_turn.as_str(),
				work.stage,
			);
		})
		.collect();

	assert_eq!(open, [("unsaved", "second", "second", Stage::Open), ("waited", "brief", "report", Stage::Open)]);
	assert!(
		sessions
			.iter()
			.any(|session| return session.details.parent.is_none() && session.details.queue_paused)
	);
}

#[test]
fn settings_that_the_host_keeps_survive_a_new_store_on_the_same_file() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	let arguments = toml::Value::Array(vec![toml::Value::String("--fast".to_owned())]);
	let variables: toml::Value = toml::from_str::<toml::Table>("LEVEL = \"2\"").expect("a table").into();

	let writes = [
		("pi", "arguments", arguments.clone()),
		("pi", "environment", variables.clone()),
		("pi", "ratio", toml::Value::Float(2.0)),
		("pi", "limit", toml::Value::Integer(3)),
		("claude-code", "limit", toml::Value::Integer(4)),
		("pi", "limit", toml::Value::Integer(5)),
	];

	let store = SessionStore::open(&path).expect("the store opens");

	for (plugin, key, value) in &writes {
		store.set_setting(plugin, key, value).expect("the value is kept");
	}

	store.remove_setting("claude-code", "limit").expect("the value is forgotten");
	drop(store);

	let store = SessionStore::open(&path).expect("the store opens again");
	let settings = store.settings().expect("the values read");

	let pi = BTreeMap::from([
		("arguments".to_owned(), arguments),
		("environment".to_owned(), variables),
		("limit".to_owned(), toml::Value::Integer(5)),
		("ratio".to_owned(), toml::Value::Float(2.0)),
	]);

	assert_eq!(settings, BTreeMap::from([("pi".to_owned(), pi.clone())]));
	assert_eq!(store.plugin_settings("pi").expect("the values read"), pi);
	assert_eq!(store.plugin_settings("claude-code").expect("the values read"), BTreeMap::new());
}
