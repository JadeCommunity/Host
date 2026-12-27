//! Sessions that the person deletes (T-0163), and what a session that waited for one of
//! them has to hear of it.

use super::database::SessionStore;
use super::error::StoreError;
use super::writes::Statements;
use super::writes::text;
use jade_protocol::SessionIdentifier;
use rusqlite::Connection;
use std::collections::HashMap;

/// The sessions that the person deleted while the one that started them, `parent`, waited
/// for them. A row goes in the write that puts the news into the conversation of the
/// parent, as a report does (D-0169).
pub(super) const DELETED_SCHEMA: &str = "
CREATE TABLE deleted_sessions (
	sequence INTEGER PRIMARY KEY,
	session TEXT NOT NULL UNIQUE,
	parent TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	title TEXT
) STRICT;

CREATE INDEX deleted_by_parent ON deleted_sessions (parent);
";

/// A session that is gone, as the one that started it hears of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedSession {
	pub session: SessionIdentifier,
	pub title: Option<String>,
}

impl SessionStore {
	/// Deletes `sessions`, which are one session and every one under it, with all that
	/// the database has of them. `told` is the first one, for the parent that has to hear
	/// of it. A host that crashes leaves all of it or nothing.
	///
	/// What is kept of them because a write failed goes too, so that a row that cannot be
	/// saved never holds this back.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written, and changes nothing then.
	pub fn delete_sessions(
		&self,
		sessions: &[SessionIdentifier],
		told: Option<(&SessionIdentifier, &DeletedSession)>,
	) -> Result<(), StoreError> {
		let mut statements = Statements::default();

		for session in sessions {
			// The foreign keys of the other tables delete the rest.
			statements.add("DELETE FROM sessions WHERE identifier = ?1", 0, [text(session.as_str())]);
		}

		if let Some((parent, DeletedSession { session, title })) = told {
			statements.add(
				"INSERT INTO deleted_sessions (session, parent, title) VALUES (?1, ?2, ?3)",
				0,
				[text(session.as_str()), text(parent.as_str()), title.clone().into()],
			);
		}

		return self.save_deletion(sessions, &statements);
	}
}

/// Takes away what `parent` heard of now.
pub(super) fn write_heard(statements: &mut Statements, heard: &[DeletedSession]) {
	for DeletedSession { session, .. } in heard {
		statements.add("DELETE FROM deleted_sessions WHERE session = ?1", 1, [text(session.as_str())]);
	}
}

/// The deleted sessions that each parent did not hear of, oldest first.
pub(super) fn read_deleted(
	connection: &Connection,
) -> Result<HashMap<SessionIdentifier, Vec<DeletedSession>>, StoreError> {
	let mut statement = connection.prepare("SELECT parent, session, title FROM deleted_sessions ORDER BY sequence")?;

	let rows = statement.query_map([], |row| {
		let deleted = DeletedSession { session: SessionIdentifier(row.get("session")?), title: row.get("title")? };

		return Ok((SessionIdentifier(row.get("parent")?), deleted));
	})?;

	let mut deleted: HashMap<_, Vec<_>> = HashMap::new();

	for row in rows {
		let (parent, session) = row?;

		deleted.entry(parent).or_default().push(session);
	}

	return Ok(deleted);
}
