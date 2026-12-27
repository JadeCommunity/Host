//! The worktrees of the sessions (T-0248).
//!
//! A row is written before anything happens to its worktree on the disk, so that the host
//! that starts after a crash knows what may be there.

use super::database::SessionStore;
use super::error::StoreError;
use super::writes::Statements;
use super::writes::number;
use super::writes::text;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionWorktree;
use jade_protocol::WorktreeOutput;
use jade_protocol::WorktreeState;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Row;
use rusqlite::params;
use std::collections::HashMap;

/// A row has no foreign key: a worktree can stay on the disk after its session is gone, and
/// only its row says that Jade made it.
pub(super) const WORKTREES_SCHEMA: &str = "
CREATE TABLE worktrees (
	session TEXT NOT NULL,
	position INTEGER NOT NULL,
	repository TEXT NOT NULL,
	folder TEXT NOT NULL,
	branch TEXT,
	made_by_jade INTEGER NOT NULL,
	state TEXT NOT NULL,
	incomplete INTEGER NOT NULL DEFAULT FALSE,
	begun INTEGER NOT NULL DEFAULT FALSE,
	told INTEGER NOT NULL DEFAULT FALSE,
	output TEXT,
	PRIMARY KEY (session, position)
) STRICT;
";

const COLUMNS: &str = "session, position, repository, folder, branch, made_by_jade, state, incomplete, begun, told";

/// A worktree of a session as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredWorktree {
	/// Its place among those of the session, from 0.
	pub position: usize,

	pub worktree: SessionWorktree,

	/// Whether a command that makes it began and may have left something. Only then is a
	/// worktree at its place the one of this session.
	pub begun: bool,

	/// Whether the agent heard of it.
	pub told: bool,
}

/// Adds the worktrees of a new session.
pub(super) fn insert_worktrees(statements: &mut Statements, session: &Session) {
	for (position, worktree) in session.worktrees.iter().enumerate() {
		statements.add(
			"INSERT INTO worktrees (session, position, repository, folder, branch, made_by_jade, state, incomplete)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
			0,
			[
				text(session.identifier.as_str()),
				number(position),
				text(worktree.repository.as_str()),
				text(worktree.folder.as_str()),
				worktree.branch.clone().into(),
				worktree.made_by_jade.into(),
				text(worktree.state.as_str()),
				worktree.incomplete.into(),
			],
		);
	}
}

/// The worktrees of every session, each in their order.
pub(super) fn read_worktrees(
	connection: &Connection,
) -> Result<HashMap<SessionIdentifier, Vec<SessionWorktree>>, StoreError> {
	let mut worktrees: HashMap<SessionIdentifier, Vec<SessionWorktree>> = HashMap::new();

	let rows: Vec<(String, StoredWorktree)> = connection
		.prepare(&format!("SELECT {COLUMNS} FROM worktrees ORDER BY session, position"))?
		.query_map([], |row| return Ok((row.get("session")?, read_worktree(row)?)))?
		.collect::<Result<_, _>>()?;

	for (session, stored) in rows {
		worktrees.entry(SessionIdentifier(session)).or_default().push(stored.worktree);
	}

	return Ok(worktrees);
}

fn read_worktree(row: &Row<'_>) -> rusqlite::Result<StoredWorktree> {
	return Ok(StoredWorktree {
		position: row.get("position")?,
		worktree: SessionWorktree {
			repository: row.get("repository")?,
			folder: row.get("folder")?,
			branch: row.get("branch")?,
			made_by_jade: row.get("made_by_jade")?,
			state: WorktreeState::from(row.get::<_, String>("state")?),
			incomplete: row.get("incomplete")?,
		},
		begun: row.get("begun")?,
		told: row.get("told")?,
	});
}

impl SessionStore {
	/// The worktrees of a session, in their order.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn worktrees(&self, session: &SessionIdentifier) -> Result<Vec<StoredWorktree>, StoreError> {
		let connection = self.lock();

		let worktrees = connection
			.prepare_cached(&format!("SELECT {COLUMNS} FROM worktrees WHERE session = ?1 ORDER BY position"))?
			.query_map([session.as_str()], read_worktree)?
			.collect::<Result<_, _>>()?;

		drop(connection);

		return Ok(worktrees);
	}

	/// Replaces what changes of a worktree. Returns whether the session has it.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn save_worktree(&self, session: &SessionIdentifier, stored: &StoredWorktree) -> Result<bool, StoreError> {
		let StoredWorktree { position, worktree, begun, told } = stored;

		let changed = self.execute(
			"UPDATE worktrees SET branch = ?3, state = ?4, incomplete = ?5, begun = ?6, told = ?7
			WHERE session = ?1 AND position = ?2",
			params![
				session.as_str(),
				position,
				worktree.branch,
				worktree.state.as_str(),
				worktree.incomplete,
				begun,
				told,
			],
		)?;

		return Ok(changed > 0);
	}

	/// Keeps what the last command of a worktree printed.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn save_worktree_output(
		&self,
		session: &SessionIdentifier,
		position: usize,
		output: &WorktreeOutput,
	) -> Result<(), StoreError> {
		self.execute(
			"UPDATE worktrees SET output = ?3 WHERE session = ?1 AND position = ?2",
			params![session.as_str(), position, serde_json::to_string(output)?],
		)?;

		return Ok(());
	}

	/// What the last command of the worktree of a session in `folder` printed, or nothing
	/// when the session has no such worktree.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn worktree_output(
		&self,
		session: &SessionIdentifier,
		folder: &str,
	) -> Result<Option<WorktreeOutput>, StoreError> {
		let output: Option<Option<String>> = self
			.lock()
			.query_row(
				"SELECT output FROM worktrees WHERE session = ?1 AND folder = ?2",
				[session.as_str(), folder],
				|row| return row.get(0),
			)
			.optional()?;

		let Some(output) = output else {
			return Ok(None);
		};

		// No command ran for it yet.
		let Some(output) = output else {
			return Ok(Some(WorktreeOutput::default()));
		};

		return Ok(Some(serde_json::from_str(&output)?));
	}
}
