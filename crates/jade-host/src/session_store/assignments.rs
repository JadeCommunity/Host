//! The work that one session asked of another, each piece of it as a row (D-0169).
//!
//! A row is written with the turn that begins the work, and it stays. Two sessions
//! write it, and each of them only what it knows itself: the one that works says
//! which turn is the last of the work, and its parent how much it heard. So neither
//! takes back what the other wrote, whichever comes first, also when a write failed
//! and goes with a later one. What the parent heard is in the write that puts it
//! into the conversation of the parent.

use super::error::StoreError;
use jade_protocol::MessageIdentifier;
use jade_protocol::SessionIdentifier;
use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use std::collections::HashMap;

/// What a parent heard of a session, as T-0200 kept it: the last turn that it asked
/// for, by its prompt, and the last one that it was told about.
pub(super) const TURN_MARKS_MIGRATION: &str = "
ALTER TABLE sessions ADD COLUMN asked_turn TEXT;
ALTER TABLE sessions ADD COLUMN reported_turn TEXT;
CREATE INDEX started_sessions ON sessions (parent) WHERE parent IS NOT NULL;
";

/// Work that is open under those marks becomes one row, up to the last turn of the
/// session.
pub(super) const ASSIGNMENTS_SCHEMA: &str = "
CREATE TABLE assignments (
	sequence INTEGER PRIMARY KEY,
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	first_turn TEXT NOT NULL,
	last_turn TEXT NOT NULL,
	resumed INTEGER NOT NULL,
	stage TEXT NOT NULL,
	UNIQUE (session, first_turn)
) STRICT;

INSERT INTO assignments (session, first_turn, last_turn, resumed, stage)
SELECT identifier, asked_turn, coalesce(json_extract(extras, '$.turnTimes[#-1].prompt'), asked_turn), FALSE, 'open'
FROM sessions
LEFT JOIN caches ON caches.session = sessions.identifier
WHERE parent IS NOT NULL AND asked_turn IS NOT NULL AND asked_turn IS NOT reported_turn
ORDER BY created_at, identifier;
";

/// The rows say what the marks said.
pub(super) const TURN_MARKS_REMOVAL: &str = "
ALTER TABLE sessions DROP COLUMN asked_turn;
ALTER TABLE sessions DROP COLUMN reported_turn;
";

/// Work that a session does because the one that started it asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
	/// The turn that began it, by its prompt. No other work of the session has it.
	pub first_turn: MessageIdentifier,

	/// The last turn of it. Other sessions woke this one after the first, or the
	/// person went on with it after it was stopped.
	pub last_turn: MessageIdentifier,

	/// Whether it goes on with work of which the parent heard that it was not
	/// finished.
	pub resumed: bool,

	pub stage: Stage,
}

/// How much of a piece of work its parent heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
	/// Nothing yet. The session works on it, waits for others, or has a report.
	Open,

	/// Nothing, and the person heard that nobody goes on with it. The parent does not
	/// wait for it any longer, and still gets a report that comes.
	Overdue,

	/// All of it, or it does not want to hear of it.
	Told,

	/// That the session did not finish it, and the parent did not stop it. Whoever
	/// goes on with it begins work of which the parent hears again.
	ToldUnfinished,
}

impl Assignment {
	/// Work that begins with `turn`.
	pub fn new(turn: MessageIdentifier, resumed: bool) -> Self {
		return Self { first_turn: turn.clone(), last_turn: turn, resumed, stage: Stage::Open };
	}
}

impl Stage {
	pub const fn as_str(self) -> &'static str {
		return match self {
			Self::Open => "open",
			Self::Overdue => "overdue",
			Self::Told => "told",
			Self::ToldUnfinished => "toldUnfinished",
		};
	}

	/// Whether the parent heard of the work, or does not want to.
	pub const fn is_told(self) -> bool {
		return matches!(self, Self::Told | Self::ToldUnfinished);
	}

	/// The stage of a row. Only a host that knows the version of the database reads it,
	/// so there is no other text in it.
	fn of(text: &str) -> Self {
		return match text {
			"overdue" => Self::Overdue,
			"told" => Self::Told,
			"toldUnfinished" => Self::ToldUnfinished,
			_ => Self::Open,
		};
	}
}

/// Saves the work that turns of `session` belong to. What its parent heard stays.
pub(super) fn write_assigned(
	transaction: &Transaction<'_>,
	session: &SessionIdentifier,
	assigned: &[Assignment],
) -> Result<(), StoreError> {
	for Assignment { first_turn, last_turn, resumed, stage } in assigned {
		transaction
			.prepare_cached(
				"INSERT INTO assignments (session, first_turn, last_turn, resumed, stage) VALUES (?1, ?2, ?3, ?4, ?5)
				ON CONFLICT (session, first_turn) DO UPDATE SET last_turn = excluded.last_turn",
			)?
			.execute(params![session.as_str(), first_turn.as_str(), last_turn.as_str(), resumed, stage.as_str()])?;
	}

	return Ok(());
}

/// Saves what the parent of the sessions in `told` heard of their work.
///
/// A row that is missing, because the write of its session failed, is added. Without
/// it, that session would report the work again when its own write goes later. One
/// that is not in the database itself has none.
pub(super) fn write_told(
	transaction: &Transaction<'_>,
	told: &[(SessionIdentifier, Assignment)],
) -> Result<(), StoreError> {
	for (session, Assignment { first_turn, last_turn, resumed, stage }) in told {
		transaction
			.prepare_cached(
				"INSERT INTO assignments (session, first_turn, last_turn, resumed, stage)
				SELECT ?1, ?2, ?3, ?4, ?5 WHERE EXISTS (SELECT 1 FROM sessions WHERE identifier = ?1)
				ON CONFLICT (session, first_turn) DO UPDATE SET stage = excluded.stage",
			)?
			.execute(params![session.as_str(), first_turn.as_str(), last_turn.as_str(), resumed, stage.as_str()])?;
	}

	return Ok(());
}

/// The work of each session that its parent did not hear of, and the last that it heard
/// of, oldest first.
pub(super) fn read_assignments(
	connection: &Connection,
) -> Result<HashMap<SessionIdentifier, Vec<Assignment>>, StoreError> {
	let mut statement = connection.prepare(
		"SELECT session, first_turn, last_turn, resumed, stage FROM assignments
		WHERE stage IN ('open', 'overdue')
			OR sequence IN (
				SELECT max(sequence) FROM assignments WHERE stage NOT IN ('open', 'overdue') GROUP BY session
			)
		ORDER BY sequence",
	)?;

	let rows = statement.query_map([], |row| {
		let assignment = Assignment {
			first_turn: MessageIdentifier(row.get("first_turn")?),
			last_turn: MessageIdentifier(row.get("last_turn")?),
			resumed: row.get("resumed")?,
			stage: Stage::of(&row.get::<_, String>("stage")?),
		};

		return Ok((SessionIdentifier(row.get("session")?), assignment));
	})?;

	let mut assignments: HashMap<_, Vec<_>> = HashMap::new();

	for row in rows {
		let (session, assignment) = row?;

		assignments.entry(session).or_default().push(assignment);
	}

	return Ok(assignments);
}

/// The sessions that `parent` started and did not hear about, oldest first. No
/// turn runs when the host starts, so each of them has a report.
pub(super) fn read_reports(
	connection: &Connection,
	parent: &SessionIdentifier,
) -> Result<Vec<SessionIdentifier>, StoreError> {
	let sessions = connection
		.prepare_cached(
			"SELECT identifier FROM sessions
			WHERE parent = ?1
				AND EXISTS (SELECT 1 FROM assignments WHERE session = identifier AND stage = 'open')
			ORDER BY created_at, identifier",
		)?
		.query_map([parent.as_str()], |row| return Ok(SessionIdentifier(row.get(0)?)))?
		.collect::<Result<_, _>>()?;

	return Ok(sessions);
}
