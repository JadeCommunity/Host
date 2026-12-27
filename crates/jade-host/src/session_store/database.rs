use super::assignments::ASSIGNMENTS_SCHEMA;
use super::assignments::Assignment;
use super::assignments::TURN_MARKS_MIGRATION;
use super::assignments::TURN_MARKS_REMOVAL;
use super::assignments::read_assignments;
use super::assignments::read_reports;
use super::assignments::write_assigned;
use super::assignments::write_told;
use super::backup;
use super::cache::SessionFacts;
use super::deleted::DELETED_SCHEMA;
use super::deleted::DeletedSession;
use super::deleted::read_deleted;
use super::deleted::write_heard;
use super::error::StoreError;
use super::images::IMAGES_SCHEMA;
use super::images::StoredImage;
use super::model::Extras;
use super::projects::MARKS_MIGRATION;
use super::queue::QUEUE_SCHEMA;
use super::queue::SENDERS_MIGRATION;
use super::queue::SavedQueue;
use super::queue::decode_prompt;
use super::queue::read_queue;
use super::requests::Ask;
use super::writes::DELETE_UPDATES;
use super::writes::Families;
use super::writes::INSERT_UPDATE;
use super::writes::Statements;
use super::writes::UPDATE_SEQUENCE;
use super::writes::number;
use super::writes::text;
use crate::event_log::EventLog;
use crate::socket::DEFAULT_RETENTION;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ContentBlock;
use jade_protocol::MessageRole;
use jade_protocol::ModelChoice;
use jade_protocol::ProjectIdentifier;
use jade_protocol::QueuedPrompt;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::Timestamp;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnTimes;
use jade_protocol::Update;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Params;
use rusqlite::Row;
use rusqlite::params;
use rusqlite::types::Value;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;

/// The name of the session database in the folder of the data (see
/// `StateDirectory::data`).
pub const DATABASE_FILE_NAME: &str = "sessions.sqlite";

/// The migrations of the database, oldest first. The version of a database,
/// in `PRAGMA user_version`, is the number of migrations it has had, so a
/// migration is only ever added at the end. A host that opens an older database
/// copies it (see [`backup`]) and runs the ones it lacks, and a new database runs
/// all of them. They are one transaction, so a database has the version of the
/// host before or that of this one, and none in between.
const MIGRATIONS: [&str; 16] = [
	SESSIONS_SCHEMA,
	LINE_COUNTS_MIGRATION,
	PROJECTS_SCHEMA,
	REQUESTS_SCHEMA,
	SETTINGS_SCHEMA,
	OPTIONAL_PROJECT_MIGRATION,
	IMAGES_SCHEMA,
	QUEUE_SCHEMA,
	PARENT_MIGRATION,
	SENDERS_MIGRATION,
	TURN_MARKS_MIGRATION,
	MARKS_MIGRATION,
	ASSIGNMENTS_SCHEMA,
	TURN_MARKS_REMOVAL,
	PICK_MIGRATION,
	DELETED_SCHEMA,
];

/// How long a write waits for another connection to the file, such as a copy
/// that a person opened, before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The index, then the cache of each session: the parts that an update
/// replaces whole, the entries of the transcript, and the log of recent
/// updates. `caches.sequence` is the newest update that the cache reflects,
/// and the log holds the updates after it, which loading applies again.
const SESSIONS_SCHEMA: &str = "
CREATE TABLE sessions (
	identifier TEXT PRIMARY KEY NOT NULL,
	agent TEXT NOT NULL,
	agent_session TEXT,
	project TEXT NOT NULL,
	plugin TEXT NOT NULL,
	folder BLOB NOT NULL,
	title TEXT,
	state TEXT NOT NULL,
	error TEXT,
	created_at INTEGER NOT NULL,
	updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE caches (
	session TEXT PRIMARY KEY NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	sequence INTEGER NOT NULL,
	extras TEXT NOT NULL
) STRICT;

CREATE TABLE transcript_entries (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	position INTEGER NOT NULL,
	entry TEXT NOT NULL,
	PRIMARY KEY (session, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE updates (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	sequence INTEGER NOT NULL,
	payload TEXT NOT NULL,
	PRIMARY KEY (session, sequence)
) STRICT, WITHOUT ROWID;
";

/// The lines that the diffs of a session added and removed (T-0056).
const LINE_COUNTS_MIGRATION: &str = "
ALTER TABLE sessions ADD COLUMN lines_added INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN lines_removed INTEGER NOT NULL DEFAULT 0;
";

/// The projects (D-0045). A folder is in the table once, and `sessions.project`
/// holds the identifier of the project of a session. SQLite cannot add a
/// foreign key to a table that exists, so the host deletes the sessions of a
/// project with the project (T-0024).
const PROJECTS_SCHEMA: &str = "
CREATE TABLE projects (
	identifier TEXT PRIMARY KEY NOT NULL,
	name TEXT NOT NULL,
	folder BLOB NOT NULL UNIQUE,
	created_at INTEGER NOT NULL
) STRICT;
";

/// The permission requests and questions that the agents asked (D-0041), with
/// who answered them, for as long as their session lasts. `ask` holds the
/// JSON of the `PermissionRequest` or the `Question`, and `position` is the
/// order of the asks of a session.
const REQUESTS_SCHEMA: &str = "
CREATE TABLE requests (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	kind TEXT NOT NULL,
	identifier TEXT NOT NULL,
	position INTEGER NOT NULL,
	status TEXT NOT NULL,
	ask TEXT NOT NULL,
	PRIMARY KEY (session, kind, identifier)
) STRICT, WITHOUT ROWID;
";

/// The values of plugin settings that a client set (D-0102).
/// `value` holds the JSON of the TOML value, so the host checks it as it
/// checks a value of the configuration file.
const SETTINGS_SCHEMA: &str = "
CREATE TABLE settings (
	plugin TEXT NOT NULL,
	key TEXT NOT NULL,
	value TEXT NOT NULL,
	PRIMARY KEY (plugin, key)
) STRICT, WITHOUT ROWID;
";

/// Lets `sessions.project` be null, for a session without a project (D-0143).
///
/// SQLite cannot take `NOT NULL` off a column, so a new column takes the place
/// of the old one. Building the table again would also do it, but dropping the
/// old table deletes the caches, the transcripts and the asks of every session
/// with it, because foreign keys are on.
const OPTIONAL_PROJECT_MIGRATION: &str = "
ALTER TABLE sessions ADD COLUMN optional_project TEXT;
UPDATE sessions SET optional_project = project;
ALTER TABLE sessions DROP COLUMN project;
ALTER TABLE sessions RENAME COLUMN optional_project TO project;
";

/// The session whose agent started a session (T-0200). A session of before has
/// none, because a person started it.
const PARENT_MIGRATION: &str = "ALTER TABLE sessions ADD COLUMN parent TEXT;";

/// What a session starts with and what it is to become, which only the memory of the
/// host had (T-0228). `pick` is the JSON of a [`SessionPick`], or null when the person
/// picked nothing.
const PICK_MIGRATION: &str = "
ALTER TABLE sessions ADD COLUMN pick TEXT;
ALTER TABLE sessions ADD COLUMN settles_after_turn INTEGER NOT NULL DEFAULT FALSE;
";

/// The kind of a row of `requests` that holds a permission request.
const PERMISSION_KIND: &str = "permission";

/// The kind of a row of `requests` that holds a question.
const QUESTION_KIND: &str = "question";

/// A session of the index as the store keeps it, with what the host needs to
/// run its agent again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSession {
	pub details: Session,

	/// The plugin that drives the session.
	pub plugin: String,

	/// The folder where the agent runs.
	pub folder: PathBuf,

	/// The sequence number of the newest update of the session's topic, or 0.
	pub sequence: u64,

	/// What its agent starts with until it gave its options.
	pub pick: SessionPick,

	/// The work that its parent waits for, and the last that it heard of, oldest first.
	pub assignments: Vec<Assignment>,

	/// The sessions that it waited for and that the person deleted, until it heard of it.
	pub deleted: Vec<DeletedSession>,

	/// What an overview shows of the session. Only read for one that another session
	/// started, because no other is in an overview.
	pub facts: SessionFacts,
}

/// What the person picked for a new session, from what its agent offers. The host
/// checked it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPick {
	/// The model and its effort (T-0078).
	pub model: Option<ModelChoice>,

	/// The permission mode (T-0152).
	pub mode: Option<String>,
}

/// The cache of a session as the store keeps it.
#[derive(Debug, Clone, Default)]
pub struct StoredCache {
	pub transcript: Vec<TranscriptEntry>,
	pub extras: Extras,

	/// Every ask of the session, in the order the agent asked.
	pub requests: Vec<Ask>,

	/// The prompts that wait, in the order they run.
	pub queue: Vec<QueuedPrompt>,

	/// The started sessions whose reports wait.
	pub reports: Vec<SessionIdentifier>,

	/// The updates of the log that came after what the transcript and the
	/// extras reflect, oldest first.
	pub updates: Vec<Update>,
}

/// What one write changes in the store, in one transaction.
#[derive(Debug, Default)]
pub struct StoreChange<'a> {
	/// Updates to add to the log, oldest first, each with its sequence number and
	/// its JSON.
	pub updates: Vec<(u64, &'a str)>,

	/// The details of the session, which replace those in the index.
	pub details: Option<&'a Session>,

	/// The cache, when it is saved with this write.
	pub cache: Option<SavedCache<'a>>,

	/// Asks that changed, each at its position among the asks of the
	/// session. They replace the asks with their keys.
	pub requests: Vec<(usize, &'a Ask)>,

	/// The images that the updates add to the transcript or to the queue.
	pub images: &'a [StoredImage],

	/// The queue of the session, when it changed.
	pub queue: Option<SavedQueue<'a>>,

	/// The work of the parent that the turn that starts belongs to.
	pub assigned: Option<&'a Assignment>,

	/// What the session heard of the work of those that it started.
	pub told: &'a [(SessionIdentifier, Assignment)],

	/// The sessions that the session heard were deleted.
	pub heard: &'a [DeletedSession],
}

impl StoreChange<'_> {
	/// What this changes in the rows of `session`, of which the log keeps the last
	/// `retention` updates.
	fn statements(&self, session: &SessionIdentifier, retention: usize) -> Result<Statements, StoreError> {
		let mut statements = Statements::default();
		let row = || return text(session.as_str());

		if let Some(details) = self.details {
			statements.add(
				"UPDATE sessions
				SET agent_session = ?2, title = ?3, state = ?4, error = ?5, updated_at = ?6,
					lines_added = ?7, lines_removed = ?8, settles_after_turn = ?9
				WHERE identifier = ?1",
				1,
				[
					row(),
					details
						.agent_session
						.as_ref()
						.map(|session| return session.as_str().to_owned())
						.into(),
					details.title.clone().into(),
					text(details.state.as_str()),
					error_of(details)?,
					number(details.updated_at.0),
					number(details.lines_added),
					number(details.lines_removed),
					details.settles_after_turn.into(),
				],
			);
		}

		for image in self.images {
			statements.add(
				"INSERT INTO images (session, identifier, media_type, bytes) VALUES (?1, ?2, ?3, ?4)",
				0,
				[row(), text(image.identifier.as_str()), text(image.media_type.as_str()), image.bytes.clone().into()],
			);
		}

		for (sequence, payload) in &self.updates {
			statements.add(INSERT_UPDATE, 0, [row(), number(*sequence), text(*payload)]);
		}

		if let Some(cache) = &self.cache {
			for (position, entry) in &cache.entries {
				statements.add(
					"INSERT OR REPLACE INTO transcript_entries (session, position, entry) VALUES (?1, ?2, ?3)",
					2,
					[row(), number(*position), text(serde_json::to_string(entry)?)],
				);
			}

			if let Some(extras) = cache.extras {
				let extras = text(serde_json::to_string(extras)?);

				statements.add("UPDATE caches SET extras = ?2 WHERE session = ?1", 1, [row(), extras]);
			}

			statements.add(UPDATE_SEQUENCE, 1, [row(), number(cache.sequence)]);
		}

		for (position, ask) in &self.requests {
			let (kind, identifier, status, json) = match ask {
				Ask::Permission(request) => (
					PERMISSION_KIND,
					request.identifier.as_str(),
					request.status.as_str(),
					serde_json::to_string(request)?,
				),
				Ask::Question(question) => (
					QUESTION_KIND,
					question.identifier.as_str(),
					question.status.as_str(),
					serde_json::to_string(question)?,
				),
			};

			statements.add(
				"INSERT OR REPLACE INTO requests (session, kind, identifier, position, status, ask)
				VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
				3,
				[row(), text(kind), text(identifier), number(*position), text(status), text(json)],
			);
		}

		if let Some(queue) = &self.queue {
			queue.write(&mut statements, session)?;
		}

		write_assigned(&mut statements, session, self.assigned);
		write_told(&mut statements, self.told);
		write_heard(&mut statements, self.heard);

		if let Some((sequence, _)) = self.updates.last() {
			let retention = u64::try_from(retention).unwrap_or(u64::MAX);

			statements.add(DELETE_UPDATES, 1, [row(), number(sequence.saturating_sub(retention))]);
		}

		return Ok(statements);
	}
}

/// The error of a session, as its column has it.
fn error_of(details: &Session) -> Result<Value, StoreError> {
	return Ok(details.error.as_ref().map(serde_json::to_string).transpose()?.into());
}

/// The parts of a cache that changed since it was saved, and the sequence
/// number of the newest update that it now reflects.
#[derive(Debug)]
pub struct SavedCache<'a> {
	pub sequence: u64,
	pub entries: Vec<(usize, &'a TranscriptEntry)>,
	pub extras: Option<&'a Extras>,
}

/// The session database (D-0041): the index of the sessions and
/// the cache of each transcript, with the log of its recent updates. It is one
/// SQLite file.
///
/// The host writes as the sessions change. Each write is one transaction, so a
/// host that stops in the middle leaves the last complete write.
pub struct SessionStore {
	connection: Mutex<Connection>,
	retention: usize,
	events: EventLog,
	pub(super) families: Mutex<Families>,
}

impl SessionStore {
	/// Opens the database at `path`, and creates it and its tables when they
	/// are missing.
	///
	/// # Errors
	///
	/// Fails when the file cannot be opened or written, when a newer host made it,
	/// and when an older host made it and it cannot be copied or migrated.
	pub fn open(path: &Path) -> Result<Self, StoreError> {
		let connection = Connection::open(path).map_err(|source| {
			return StoreError::Open { path: path.to_path_buf(), source };
		})?;

		return Self::prepare(connection, path);
	}

	/// Keeps the last `retention` updates of each session in the log, and at
	/// least one, in place of [`DEFAULT_RETENTION`]. The topic of each session
	/// keeps as many.
	#[must_use]
	pub fn with_retention(mut self, retention: usize) -> Self {
		self.retention = retention.max(1);

		return self;
	}

	/// Writes what happens to the sessions to `events` too, so that it can be explained
	/// afterwards. A store without it keeps no such log.
	#[must_use]
	pub fn with_events(mut self, events: EventLog) -> Self {
		self.events = events;

		return self;
	}

	/// The log of what the host decides about the sessions.
	#[must_use]
	pub const fn events(&self) -> &EventLog {
		return &self.events;
	}

	/// How many updates of each session the log keeps.
	#[must_use]
	pub const fn retention(&self) -> usize {
		return self.retention;
	}

	/// Every session of the index, oldest first.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read or holds values that are not
	/// valid.
	pub fn sessions(&self) -> Result<Vec<StoredSession>, StoreError> {
		let connection = self.lock();

		let mut assignments = read_assignments(&connection)?;
		let mut deleted = read_deleted(&connection)?;

		let sessions: Vec<StoredSession> = connection
			.prepare(
				"SELECT
					identifier, agent, agent_session, project, parent, plugin, folder, title, state, error,
					created_at, updated_at, lines_added, lines_removed, settles_after_turn, pick,
					EXISTS (SELECT 1 FROM queued_prompts WHERE queued_prompts.session = sessions.identifier)
						OR EXISTS (
							SELECT 1 FROM sessions AS started
							JOIN assignments ON assignments.session = started.identifier
							WHERE started.parent = sessions.identifier AND assignments.stage = 'open'
						)
						OR EXISTS (SELECT 1 FROM deleted_sessions WHERE deleted_sessions.parent = sessions.identifier)
						AS has_queue,
					CASE WHEN parent IS NOT NULL THEN (
						SELECT json_extract(extras, '$.usage.cost') FROM caches WHERE caches.session = sessions.identifier
					) END AS cost,
					CASE WHEN parent IS NOT NULL THEN (
						SELECT json_extract(extras, '$.turnTimes[#-1]') FROM caches WHERE caches.session = sessions.identifier
					) END AS last_turn,
					max(
						coalesce((SELECT max(sequence) FROM updates WHERE updates.session = sessions.identifier), 0),
						coalesce((SELECT sequence FROM caches WHERE caches.session = sessions.identifier), 0)
					) AS sequence
				FROM sessions
				ORDER BY created_at, identifier",
			)?
			.query_and_then([], |row| return read_session(row, &mut assignments, &mut deleted))?
			.collect::<Result<_, _>>()?;

		drop(connection);

		let mut families = self.families();

		for StoredSession { details, .. } in &sessions {
			families.add(&details.identifier, details.parent.as_ref());
		}

		drop(families);

		return Ok(sessions);
	}

	/// Adds a session to the index, with an empty cache.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written, as when the session is
	/// already in it.
	pub fn insert(&self, session: &StoredSession) -> Result<(), StoreError> {
		let details = &session.details;
		let mut statements = Statements::default();

		let pick = (session.pick != SessionPick::default())
			.then(|| return serde_json::to_string(&session.pick))
			.transpose()?;

		statements.add(
			"INSERT INTO sessions
				(identifier, agent, agent_session, project, parent, plugin, folder, title, state, error, created_at,
				updated_at, lines_added, lines_removed, pick)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
			0,
			[
				text(details.identifier.as_str()),
				text(details.agent.as_str()),
				details
					.agent_session
					.as_ref()
					.map(|session| return session.as_str().to_owned())
					.into(),
				details
					.project
					.as_ref()
					.map(|project| return project.as_str().to_owned())
					.into(),
				details.parent.as_ref().map(|parent| return parent.as_str().to_owned()).into(),
				text(&session.plugin),
				session.folder.as_os_str().as_bytes().to_vec().into(),
				details.title.clone().into(),
				text(details.state.as_str()),
				error_of(details)?,
				number(details.created_at.0),
				number(details.updated_at.0),
				number(details.lines_added),
				number(details.lines_removed),
				pick.into(),
			],
		);

		statements.add(
			"INSERT INTO caches (session, sequence, extras) VALUES (?1, ?2, ?3)",
			0,
			[
				text(details.identifier.as_str()),
				number(session.sequence),
				text(serde_json::to_string(&Extras::default())?),
			],
		);

		self.families().add(&details.identifier, details.parent.as_ref());

		return self.save(&details.identifier, statements);
	}

	/// Replaces the details of a session in the index.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn save_details(&self, details: &Session) -> Result<(), StoreError> {
		let change = StoreChange { details: Some(details), ..StoreChange::default() };

		return self.write(&details.identifier, &change);
	}

	/// The cache of a session. A session without one has an empty cache.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read or holds values that are not
	/// valid.
	pub fn cache(&self, session: &SessionIdentifier) -> Result<StoredCache, StoreError> {
		let connection = self.lock();

		let cache: Option<(u64, String)> = connection
			.query_row("SELECT sequence, extras FROM caches WHERE session = ?1", [session.as_str()], |row| {
				return Ok((row.get(0)?, row.get(1)?));
			})
			.optional()?;

		let Some((sequence, extras)) = cache else {
			return Ok(StoredCache::default());
		};

		let transcript: Vec<String> = connection
			.prepare_cached("SELECT entry FROM transcript_entries WHERE session = ?1 ORDER BY position")?
			.query_map([session.as_str()], |row| return row.get(0))?
			.collect::<Result<_, _>>()?;

		let updates: Vec<String> = connection
			.prepare_cached("SELECT payload FROM updates WHERE session = ?1 AND sequence > ?2 ORDER BY sequence")?
			.query_map(params![session.as_str(), sequence], |row| return row.get(0))?
			.collect::<Result<_, _>>()?;

		let requests: Vec<(String, String)> = connection
			.prepare_cached("SELECT kind, ask FROM requests WHERE session = ?1 ORDER BY position")?
			.query_map([session.as_str()], |row| return Ok((row.get(0)?, row.get(1)?)))?
			.collect::<Result<_, _>>()?;

		let queue = read_queue(&connection, session)?;
		let reports = read_reports(&connection, session)?;

		// The JSON of a transcript can take a while, and the other sessions can use the connection meanwhile.
		drop(connection);

		return Ok(StoredCache {
			transcript: transcript
				.iter()
				.map(|entry| return serde_json::from_str(entry))
				.collect::<Result<_, _>>()?,
			extras: serde_json::from_str(&extras)?,
			requests: requests
				.iter()
				.map(|(kind, ask)| return decode_ask(kind, ask))
				.collect::<Result<_, _>>()?,
			queue: queue.into_iter().map(decode_prompt).collect::<Result<_, _>>()?,
			reports,
			updates: updates
				.iter()
				.map(|payload| return serde_json::from_str(payload))
				.collect::<Result<_, _>>()?,
		});
	}

	/// The paths of the files that the agent of a session said it edited, as it wrote
	/// them. Each comes once, the one that it edited last first, and at most `limit`.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn edited_paths(&self, session: &SessionIdentifier, limit: u32) -> Result<Vec<String>, StoreError> {
		let connection = self.lock();

		// The type comes first in what the host writes, so the texts of the other entries are not read as JSON.
		let paths = connection
			.prepare_cached(
				"SELECT json_extract(entry, '$.path') AS path FROM transcript_entries
				WHERE session = ?1 AND substr(entry, 1, 14) = '{\"type\":\"diff\"'
				GROUP BY path ORDER BY max(position) DESC LIMIT ?2",
			)?
			.query_map(params![session.as_str(), limit], |row| return row.get(0))?
			.collect::<Result<_, _>>()?;

		drop(connection);

		return Ok(paths);
	}

	/// The content of the first message of the person in the transcript of a
	/// session. It reads the entries up to that message and no further.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read or holds values that are not
	/// valid.
	pub fn first_prompt(&self, session: &SessionIdentifier) -> Result<Option<Vec<ContentBlock>>, StoreError> {
		return self
			.lock()
			.prepare_cached("SELECT entry FROM transcript_entries WHERE session = ?1 ORDER BY position")?
			.query_and_then([session.as_str()], |row| {
				return Ok(serde_json::from_str(&row.get::<_, String>(0)?)?);
			})?
			.find_map(|entry| {
				return match entry {
					Ok(TranscriptEntry::Message(message)) if message.role == MessageRole::User => {
						Some(Ok(message.content))
					}
					Ok(_) => None,
					Err(error) => Some(Err(error)),
				};
			})
			.transpose();
	}

	/// Writes `change` for `session` in one transaction. Adding updates to
	/// the log drops the updates that the log no longer keeps, except those
	/// that the saved cache does not reflect yet.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn write(&self, session: &SessionIdentifier, change: &StoreChange<'_>) -> Result<(), StoreError> {
		return self.save(session, change.statements(session, self.retention)?);
	}

	/// Runs one statement, and returns how many rows it changed.
	pub(super) fn execute(&self, statement: &str, parameters: impl Params) -> Result<usize, StoreError> {
		let connection = self.lock();
		let changed = connection.prepare_cached(statement)?.execute(parameters)?;
		drop(connection);

		return Ok(changed);
	}

	pub(super) fn lock(&self) -> MutexGuard<'_, Connection> {
		// A panic inside a transaction drops it, which rolls it back, so the
		// connection is usable.
		return self.connection.lock().unwrap_or_else(PoisonError::into_inner);
	}

	fn prepare(mut connection: Connection, path: &Path) -> Result<Self, StoreError> {
		connection.busy_timeout(BUSY_TIMEOUT)?;

		// The write-ahead log lets a write go on while another connection
		// reads, and `NORMAL` syncs at checkpoints, which keeps every committed
		// write after a crash of the host and loses at most the last ones after
		// a crash of the system.
		connection
			.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;

		let version: i64 = connection.pragma_query_value(None, "user_version", |row| return row.get(0))?;
		let supported = i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX);

		if version > supported {
			let copy = backup::find(path, supported);

			return Err(StoreError::NewerDatabase { found: version, supported, copy });
		}

		// A new database has version 0, and nothing to copy.
		match version {
			_ if version == supported => {}
			0 => migrate(&mut connection, version, supported)?,
			_ => {
				let copy = backup::create(&connection, path, version).map_err(|source| {
					return StoreError::Copy { path: path.to_path_buf(), version, source };
				})?;

				migrate(&mut connection, version, supported)
					.map_err(|source| return StoreError::Migration { version, supported, copy, source })?;
			}
		}

		return Ok(Self {
			connection: Mutex::new(connection),
			retention: DEFAULT_RETENTION,
			events: EventLog::default(),
			families: Mutex::default(),
		});
	}
}

/// Runs the migrations that a database at `version` lacks, all of them or none.
fn migrate(connection: &mut Connection, version: i64, supported: i64) -> rusqlite::Result<()> {
	let transaction = connection.transaction()?;

	for migration in MIGRATIONS.iter().skip(usize::try_from(version).unwrap_or_default()) {
		transaction.execute_batch(migration)?;
	}

	transaction.pragma_update(None, "user_version", supported)?;

	return transaction.commit();
}

/// The ask that a row of `requests` holds, from its kind and its JSON.
fn decode_ask(kind: &str, json: &str) -> Result<Ask, StoreError> {
	if kind == QUESTION_KIND {
		return Ok(Ask::Question(serde_json::from_str(json)?));
	}

	return Ok(Ask::Permission(serde_json::from_str(json)?));
}

/// What an overview shows of a session. A turn without an end was running when the host
/// stopped.
fn read_facts(row: &Row<'_>) -> Result<SessionFacts, StoreError> {
	let cost: Option<String> = row.get("cost")?;
	let last_turn: Option<String> = row.get("last_turn")?;

	let last_turn = last_turn
		.map(|turn| return serde_json::from_str::<TurnTimes>(&turn))
		.transpose()?
		.map(|turn| {
			let is_open = turn.ended_at.is_none() && turn.stop_reason.is_none();

			return TurnTimes {
				stop_reason: turn.stop_reason.or_else(|| return is_open.then_some(StopReason::HostStopped)),
				..turn
			};
		});

	return Ok(SessionFacts { cost: cost.as_deref().map(serde_json::from_str).transpose()?, last_turn });
}

/// The session that a row of the query of `SessionStore::sessions` holds, with its
/// work of `assignments` and what it has to hear of `deleted`.
fn read_session(
	row: &Row<'_>,
	assignments: &mut HashMap<SessionIdentifier, Vec<Assignment>>,
	deleted: &mut HashMap<SessionIdentifier, Vec<DeletedSession>>,
) -> Result<StoredSession, StoreError> {
	let folder: Vec<u8> = row.get("folder")?;
	let error: Option<String> = row.get("error")?;
	let pick: Option<String> = row.get("pick")?;

	let details = Session {
		identifier: SessionIdentifier(row.get("identifier")?),
		agent: AgentIdentifier(row.get("agent")?),
		agent_session: row.get::<_, Option<String>>("agent_session")?.map(AgentSessionIdentifier),
		project: row.get::<_, Option<String>>("project")?.map(ProjectIdentifier),
		parent: row.get::<_, Option<String>>("parent")?.map(SessionIdentifier),
		title: row.get("title")?,
		state: SessionState::from(row.get::<_, String>("state")?),
		// Only a running agent asks the person, and none runs yet.
		waiting_for_person: false,
		settles_after_turn: row.get("settles_after_turn")?,
		// Every queue is paused when the host starts, also one that has only reports.
		queue_paused: row.get("has_queue")?,
		woken_too_often: false,
		error: error.as_deref().map(serde_json::from_str).transpose()?,
		created_at: Timestamp(row.get("created_at")?),
		updated_at: Timestamp(row.get("updated_at")?),
		lines_added: row.get("lines_added")?,
		lines_removed: row.get("lines_removed")?,
	};

	return Ok(StoredSession {
		assignments: assignments.remove(&details.identifier).unwrap_or_default(),
		deleted: deleted.remove(&details.identifier).unwrap_or_default(),
		details,
		plugin: row.get("plugin")?,
		folder: PathBuf::from(OsStr::from_bytes(&folder)),
		sequence: row.get("sequence")?,
		pick: pick
			.map(|pick| return serde_json::from_str(&pick))
			.transpose()?
			.unwrap_or_default(),
		facts: read_facts(row)?,
	});
}
