use super::error::StoreError;
use jade_protocol::MessageIdentifier;
use jade_protocol::SessionIdentifier;
use rusqlite::Connection;
use rusqlite::Transaction;

/// What a parent heard of the sessions that its agent started (T-0200).
/// `asked_turn` is the last turn that the parent asked for, by its prompt, and
/// `reported_turn` the last one that it was told about. While they differ, a
/// report is still to come.
pub(super) const REPORTS_MIGRATION: &str = "
ALTER TABLE sessions ADD COLUMN asked_turn TEXT;
ALTER TABLE sessions ADD COLUMN reported_turn TEXT;
CREATE INDEX started_sessions ON sessions (parent) WHERE parent IS NOT NULL;
";

/// The turns of a started session that its parent asked for and heard about, by
/// their prompts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportMarks {
	/// The last one that the parent asked for.
	pub asked: Option<MessageIdentifier>,

	/// The last one that the parent was told about, or that it does not want to
	/// hear about.
	pub reported: Option<MessageIdentifier>,
}

impl ReportMarks {
	/// Whether the parent asked for a turn that it has not heard about. That turn
	/// can still run.
	#[must_use]
	pub fn is_open(&self) -> bool {
		return self.asked != self.reported;
	}
}

/// Saves that the turn `asked` of `session` starts because its parent asked for it,
/// and that the parents of the sessions in `reported` heard about their turns.
pub(super) fn write_marks(
	transaction: &Transaction<'_>,
	session: &SessionIdentifier,
	asked: Option<&MessageIdentifier>,
	reported: &[(SessionIdentifier, MessageIdentifier)],
) -> Result<(), StoreError> {
	if let Some(turn) = asked {
		transaction
			.prepare_cached("UPDATE sessions SET asked_turn = ?2 WHERE identifier = ?1")?
			.execute([session.as_str(), turn.as_str()])?;
	}

	for (started, turn) in reported {
		transaction
			.prepare_cached("UPDATE sessions SET reported_turn = ?2 WHERE identifier = ?1")?
			.execute([started.as_str(), turn.as_str()])?;
	}

	return Ok(());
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
			WHERE parent = ?1 AND asked_turn IS NOT reported_turn
			ORDER BY created_at, identifier",
		)?
		.query_map([parent.as_str()], |row| return Ok(SessionIdentifier(row.get(0)?)))?
		.collect::<Result<_, _>>()?;

	return Ok(sessions);
}
