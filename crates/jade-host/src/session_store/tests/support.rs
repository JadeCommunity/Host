//! A host that serves sessions kept by [`SessionCache`] without agents, so a
//! test publishes the updates it needs, and the updates that the tests
//! publish.

use crate::agent::tests::support::Client;
use crate::session_store::SessionCache;
use crate::session_store::SessionIndex;
use crate::session_store::SessionPick;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredSession;
use crate::socket::Router;
use crate::socket::Server;
use crate::socket::Snapshot;
use crate::socket::Topic;
use crate::socket::UnixSocketListener;
use crate::state::StateDirectory;
use jade_protocol::AgentIdentifier;
use jade_protocol::ContentBlock;
use jade_protocol::DiffIdentifier;
use jade_protocol::DiffUpdate;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageUpdate;
use jade_protocol::ProjectIdentifier;
use jade_protocol::SESSION_TOPIC_PREFIX;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::TextContent;
use jade_protocol::Timestamp;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::TurnUpdate;
use jade_protocol::Update;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use tempfile::TempDir;
use tokio::task::JoinHandle;

type Registry = Arc<Mutex<HashMap<String, Arc<TestSession>>>>;

/// A host with a session store in a temporary folder, which serves the topic
/// `index` and the topic of each session it creates.
pub struct TestHost {
	directory: TempDir,
	pub store: Arc<SessionStore>,
	pub index: Arc<SessionIndex>,
	sessions: Registry,
	socket: PathBuf,
	server: JoinHandle<()>,
}

impl TestHost {
	/// A host whose store and topics keep the last `retention` updates of
	/// each session.
	pub fn new(retention: usize) -> Self {
		// The socket path stays under the 104 bytes of macOS.
		let directory = tempfile::Builder::new()
			.prefix("js")
			.tempdir_in("/tmp")
			.expect("a temporary folder");

		let store = SessionStore::open(&database(directory.path()))
			.expect("the store opens")
			.with_retention(retention);

		let store = Arc::new(store);
		let index = SessionIndex::new(Vec::new());
		let sessions = Registry::default();

		let found = Arc::clone(&sessions);
		let router = Router::new().topic(INDEX_TOPIC, index.topic().clone()).topic_family(
			SESSION_TOPIC_PREFIX,
			move |identifier| {
				return lock(&found).get(identifier).map(|session| return session.topic.clone());
			},
		);

		let state = StateDirectory::open(directory.path().join("s")).expect("the state directory");
		let listener = UnixSocketListener::bind_in(&state).expect("the socket");
		let socket = listener.path().to_path_buf();
		let server = Server::new(router);

		let server = tokio::spawn(async move {
			let _ = server.serve(listener).await;
		});

		return Self { directory, store, index, sessions, socket, server };
	}

	/// The path of the database, to open it again as a host that restarted.
	pub fn database(&self) -> PathBuf {
		return database(self.directory.path());
	}

	/// Creates a session with an empty transcript.
	pub fn create(&self, identifier: &str) -> Arc<TestSession> {
		let session = TestSession::create(&self.store, &self.index, details(identifier));
		lock(&self.sessions).insert(identifier.to_owned(), Arc::clone(&session));

		return session;
	}

	pub async fn client(&self) -> Client {
		return Client::connect(&self.socket, None).await;
	}
}

impl Drop for TestHost {
	fn drop(&mut self) {
		self.server.abort();
	}
}

/// One session, kept under a lock as the host keeps its sessions.
pub struct TestSession {
	cache: Mutex<SessionCache>,
	topic: Topic,
}

impl TestSession {
	pub fn create(store: &Arc<SessionStore>, index: &Arc<SessionIndex>, details: Session) -> Arc<Self> {
		return Arc::new_cyclic(|session| {
			let topic = topic(session, 0, store);

			let cache = SessionCache::create(
				details,
				"scripted",
				Path::new("/tmp"),
				&SessionPick::default(),
				topic.clone(),
				Arc::clone(store),
				Arc::clone(index),
			);

			return Self { cache: Mutex::new(cache), topic };
		});
	}

	/// A session that `store` kept, as a host that restarted has it.
	pub fn restore(store: &Arc<SessionStore>, stored: StoredSession) -> Arc<Self> {
		let index = SessionIndex::new(vec![stored.details.clone()]);

		return Arc::new_cyclic(|session| {
			let topic = topic(session, stored.sequence, store);
			let cache = SessionCache::restore(stored.details, stored.facts, topic.clone(), Arc::clone(store), index);

			return Self { cache: Mutex::new(cache), topic };
		});
	}

	pub fn publish(&self, update: &Update) {
		self.lock().publish(update);
	}

	pub fn snapshot(&self) -> Snapshot {
		return self.read().expect("the session reads");
	}

	/// A snapshot as the host takes one, which fails while the store cannot be read.
	pub fn read(&self) -> Result<Snapshot, StoreError> {
		return self.lock().snapshot();
	}

	fn lock(&self) -> MutexGuard<'_, SessionCache> {
		return self.cache.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

fn topic(session: &Weak<TestSession>, latest: u64, store: &SessionStore) -> Topic {
	let session = session.clone();

	return Topic::with_stored_snapshots(store.retention(), latest, move || {
		return session.upgrade().map(|session| return session.read());
	});
}

fn database(directory: &Path) -> PathBuf {
	return directory.join("sessions.sqlite");
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	return mutex.lock().unwrap_or_else(PoisonError::into_inner);
}

/// What takes each migration back that added something, the newest first, with the
/// version that it made.
const UNDONE_MIGRATIONS: [(i64, &str); 14] = [
	(17, "DROP TABLE worktrees;"),
	(
		16,
		"ALTER TABLE projects DROP COLUMN new_worktree;
		ALTER TABLE projects DROP COLUMN create_worktree_command;
		ALTER TABLE projects DROP COLUMN remove_worktree_command;",
	),
	(
		15,
		"ALTER TABLE sessions DROP COLUMN pick;
		ALTER TABLE sessions DROP COLUMN settles_after_turn;",
	),
	(
		14,
		"ALTER TABLE sessions ADD COLUMN asked_turn TEXT;
		ALTER TABLE sessions ADD COLUMN reported_turn TEXT;",
	),
	(13, "DROP TABLE assignments;"),
	(
		12,
		"ALTER TABLE projects DROP COLUMN icon;
		ALTER TABLE projects DROP COLUMN color;",
	),
	(
		11,
		"DROP INDEX started_sessions;
		ALTER TABLE sessions DROP COLUMN asked_turn;
		ALTER TABLE sessions DROP COLUMN reported_turn;",
	),
	(10, "ALTER TABLE queued_prompts DROP COLUMN senders;"),
	(9, "ALTER TABLE sessions DROP COLUMN parent;"),
	(8, "DROP TABLE queued_prompts;"),
	(7, "DROP TABLE images;"),
	(5, "DROP TABLE settings;"),
	(4, "DROP TABLE requests;"),
	(3, "DROP TABLE projects;"),
];

/// Creates an empty database as a host with an older `version` of it left it.
pub fn create_older_database(path: &Path, version: i64) {
	drop(SessionStore::open(path).expect("the store opens"));

	let connection = Connection::open(path).expect("the file opens");

	for (made, undo) in UNDONE_MIGRATIONS {
		if made > version {
			connection.execute_batch(undo).expect("the migration is taken back");
		}
	}

	connection
		.pragma_update(None, "user_version", version)
		.expect("the version is set");
}

/// The details of a new, active session.
pub fn details(identifier: &str) -> Session {
	return Session {
		identifier: SessionIdentifier::new(identifier),
		agent: AgentIdentifier::new("scripted"),
		agent_session: None,
		project: Some(ProjectIdentifier::new("first")),
		parent: None,
		title: None,
		state: SessionState::Active,
		waiting_for_person: false,
		settles_after_turn: false,
		queue_paused: false,
		woken_too_often: false,
		error: None,
		created_at: Timestamp(1),
		updated_at: Timestamp(1),
		lines_added: 0,
		lines_removed: 0,
		worktrees: Vec::new(),
	};
}

/// A message of the agent with one block of text.
pub fn message(session: &str, message: &str, text: &str) -> Update {
	return Update::SessionMessage(MessageUpdate {
		session: SessionIdentifier::new(session),
		message: MessageIdentifier::new(message),
		role: MessageRole::Assistant,
		content: Some(vec![ContentBlock::Text(TextContent::new(text))]),
		senders: Vec::new(),
	});
}

/// A diff of the agent: `old` becomes `new` in `src/main.rs`.
pub fn diff(session: &str, diff: &str, old: Option<&str>, new: &str) -> Update {
	return Update::SessionDiff(DiffUpdate {
		session: SessionIdentifier::new(session),
		diff: DiffIdentifier::new(diff),
		tool_call: None,
		path: "src/main.rs".to_owned(),
		old_text: old.map(str::to_owned),
		new_text: new.to_owned(),
	});
}

/// A piece of text that streams into a message of the agent.
pub fn chunk(session: &str, message: &str, text: &str) -> Update {
	return Update::SessionMessageChunk(MessageChunk {
		session: SessionIdentifier::new(session),
		message: MessageIdentifier::new(message),
		role: MessageRole::Assistant,
		content: ContentBlock::Text(TextContent::new(text)),
	});
}

/// The turn of the session changes state.
pub fn turn(session: &str, state: TurnState) -> Update {
	return Update::SessionTurn(TurnUpdate {
		session: SessionIdentifier::new(session),
		state,
		stop_reason: None,
		times: None,
	});
}

/// The snapshot that `update` carries.
pub fn snapshot_of(update: &Update) -> &SessionSnapshot {
	let Update::SessionSnapshot(snapshot) = update else {
		panic!("expected a snapshot, got {update:?}");
	};

	return snapshot;
}

/// The text of each message of a transcript, in order, with its identifier.
pub fn messages(transcript: &[TranscriptEntry]) -> Vec<(String, String)> {
	return transcript
		.iter()
		.filter_map(|entry| {
			let TranscriptEntry::Message(message) = entry else {
				return None;
			};

			let text = message
				.content
				.iter()
				.filter_map(|block| {
					return match block {
						ContentBlock::Text(text) => Some(text.text.as_str()),
						_ => None,
					};
				})
				.collect();

			return Some((message.identifier.to_string(), text));
		})
		.collect();
}
