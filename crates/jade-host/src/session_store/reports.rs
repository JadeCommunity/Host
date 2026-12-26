use super::assignments::Assignment;
use super::error::StoreError;
use jade_protocol::MessageIdentifier;
use jade_protocol::SessionIdentifier;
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

/// Keeps the marks of T-0200 as the rows of assignments have them, for the tests that
/// read them.
pub(super) fn write_marks(
	transaction: &Transaction<'_>,
	session: &SessionIdentifier,
	assigned: &[Assignment],
	told: &[(SessionIdentifier, Assignment)],
) -> Result<(), StoreError> {
	for assignment in assigned {
		transaction
			.prepare_cached("UPDATE sessions SET asked_turn = ?2 WHERE identifier = ?1")?
			.execute([session.as_str(), assignment.last_turn.as_str()])?;
	}

	for (started, _) in told {
		transaction
			.prepare_cached("UPDATE sessions SET reported_turn = asked_turn WHERE identifier = ?1")?
			.execute([started.as_str()])?;
	}

	return Ok(());
}
