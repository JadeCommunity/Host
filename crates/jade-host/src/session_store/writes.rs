//! The writes of the sessions, which go to the database a family at a time (D-0169).
//!
//! A family is a session of the person and every one under it. What one of them says of
//! another, such as that a parent heard of a turn, is true only with what the other one
//! wrote. So a write that fails is kept, and goes before the next one of the family in the
//! same transaction. A host that dies leaves a family as it was at one moment.
//!
//! When nobody writes, whoever waits for [`SessionStore::kept_writes`] calls
//! [`SessionStore::save_kept`] again.
//!
//! A row that can never be saved holds back its whole family, and each session of it that
//! writes shows the error. No statement makes such a row, because one that is added has a
//! new random identifier and one that is there is replaced. That leaves a damaged place in
//! the file and a text of more than a gigabyte, and a family that agrees with itself is
//! worth more than what such a fault would let through.

use super::database::SessionStore;
use super::error::StoreError;
use crate::event_log::Detail;
use jade_protocol::SessionIdentifier;
use rusqlite::params_from_iter;
use rusqlite::types::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use tokio::sync::Notify;

/// An update of the log: its session, its number and its JSON.
pub(super) const INSERT_UPDATE: &str =
	"INSERT OR REPLACE INTO updates (session, sequence, payload) VALUES (?1, ?2, ?3)";

/// The number of the last update that the saved transcript has.
pub(super) const UPDATE_SEQUENCE: &str = "UPDATE caches SET sequence = ?2 WHERE session = ?1";

/// Lets the updates go up to a number, as far as the saved transcript has them.
pub(super) const DELETE_UPDATES: &str = "DELETE FROM updates
	WHERE session = ?1 AND sequence <= min(?2, (SELECT sequence FROM caches WHERE session = ?1))";

/// A statement of a write, with what it needs to run later.
#[derive(Debug)]
struct Statement {
	text: &'static str,

	/// How many of the first parameters say what it writes whole.
	key: usize,

	/// The first one is the session of the rows.
	parameters: Vec<Value>,
}

/// The statements of one write or of several, in order.
#[derive(Debug, Default)]
pub(super) struct Statements(Vec<Statement>);

/// Which sessions belong together, and what of them is not saved.
#[derive(Debug, Default)]
pub(super) struct Families {
	/// Who started each session, or nothing for one of the person.
	parents: HashMap<SessionIdentifier, Option<SessionIdentifier>>,

	/// The writes that failed, by the session at the top.
	kept: HashMap<SessionIdentifier, Statements>,

	/// Hears of each write that is kept.
	signal: Arc<Notify>,
}

impl Statements {
	/// Adds a statement. Among those that are kept, a later one with the same first `key`
	/// parameters takes its place, so that a disk that is full for long does not fill the
	/// memory. With 0, each one has to run.
	pub fn add<const COUNT: usize>(&mut self, text: &'static str, key: usize, parameters: [Value; COUNT]) {
		self.0.push(Statement { text, key, parameters: parameters.into() });
	}

	/// Adds the later statements of a write of `session` to those that are kept.
	fn follow_with(&mut self, later: Self, session: &SessionIdentifier) {
		for statement in later.0 {
			let replaced = self.0.iter().rposition(|earlier| return earlier.is_replaced_by(&statement));

			if let Some(position) = replaced {
				self.0.remove(position);
			}

			self.0.push(statement);
		}

		self.drop_old_updates(session);
	}

	/// Drops the updates of `session` that [`DELETE_UPDATES`] would delete after them, so
	/// that the log takes no more room here than in the database.
	fn drop_old_updates(&mut self, session: &SessionIdentifier) {
		let last = |text: &str| {
			return self
				.0
				.iter()
				.rev()
				.find_map(|statement| return statement.number_of(text, session));
		};

		let Some(old) = last(DELETE_UPDATES)
			.zip(last(UPDATE_SEQUENCE))
			.map(|(old, saved)| return old.min(saved))
		else {
			return;
		};

		self.0.retain(|statement| {
			return statement
				.number_of(INSERT_UPDATE, session)
				.is_none_or(|number| return number > old);
		});
	}
}

impl Statement {
	/// Whether it writes rows of one of `sessions`.
	fn is_of(&self, sessions: &[SessionIdentifier]) -> bool {
		return matches!(self.parameters.first(), Some(Value::Text(of)) if {
			sessions.iter().any(|session| return session.as_str() == of)
		});
	}

	fn is_replaced_by(&self, later: &Self) -> bool {
		return later.key > 0
			&& self.text == later.text
			&& self
				.parameters
				.iter()
				.take(later.key)
				.eq(later.parameters.iter().take(later.key));
	}

	/// The number after the session, when this is the statement `text` for `session`.
	fn number_of(&self, text: &str, session: &SessionIdentifier) -> Option<i64> {
		return match self.parameters.as_slice() {
			[Value::Text(of), Value::Integer(number), ..] if self.text == text && of == session.as_str() => {
				Some(*number)
			}
			_ => None,
		};
	}
}

impl Families {
	/// Says who started `session`.
	pub fn add(&mut self, session: &SessionIdentifier, parent: Option<&SessionIdentifier>) {
		self.parents.insert(session.clone(), parent.cloned());
	}

	/// The session at the top of the family of `session`, or nothing when the store does
	/// not have `session`.
	fn top_of(&self, session: &SessionIdentifier) -> Option<SessionIdentifier> {
		let (mut top, mut parent) = self.parents.get_key_value(session)?;

		while let Some(above) = parent.as_ref().and_then(|parent| return self.parents.get_key_value(parent)) {
			(top, parent) = above;
		}

		return Some(top.clone());
	}
}

impl SessionStore {
	/// Hears of each write that is kept because it failed.
	#[must_use]
	pub fn kept_writes(&self) -> Arc<Notify> {
		return Arc::clone(&self.families().signal);
	}

	/// Tries again to save what is kept. What fails again is kept again.
	pub fn save_kept(&self) {
		let mut families = self.families();
		let tops: Vec<_> = families.kept.keys().cloned().collect();

		for top in tops {
			let _ = self.save_family(&mut families, &top, &top, Statements::default());
		}

		drop(families);
	}

	/// Forgets what is kept, as a host that was killed does.
	#[cfg(test)]
	pub fn crash(&self) {
		self.families().kept.clear();
	}

	/// Forgets `sessions`, which are about to be deleted, and what is kept of them.
	pub fn forget<'a>(&self, sessions: impl IntoIterator<Item = &'a SessionIdentifier>) {
		let mut families = self.families();

		for session in sessions {
			families.parents.remove(session);
			families.kept.remove(session);
		}
	}

	/// Saves `statements` of `session`, with what is kept of its family.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written. The statements are kept then.
	pub(super) fn save(&self, session: &SessionIdentifier, statements: Statements) -> Result<(), StoreError> {
		let mut families = self.families();

		let saved = match families.top_of(session) {
			Some(top) => self.save_family(&mut families, &top, session, statements),
			// It or its project is gone, so it has no place in the database any more.
			None => self.run(&statements.0),
		};

		drop(families);

		return saved;
	}

	/// Runs `deletion`, which deletes `sessions`, after what is kept of the rest of their
	/// family, and forgets them. What is kept of the sessions themselves is not written.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written. The family keeps what it kept then, and
	/// not the deletion, so that it never happens after it was said to have failed.
	pub(super) fn save_deletion(
		&self,
		sessions: &[SessionIdentifier],
		deletion: &Statements,
	) -> Result<(), StoreError> {
		let mut families = self.families();
		let top = sessions.first().and_then(|session| return families.top_of(session));
		let kept = top.as_ref().and_then(|top| return families.kept.get(top));

		let others = kept
			.into_iter()
			.flat_map(|kept| return &kept.0)
			.filter(|statement| return !statement.is_of(sessions));

		self.run(others.chain(&deletion.0))?;

		if let Some(top) = top {
			families.kept.remove(&top);
		}

		for session in sessions {
			families.parents.remove(session);
		}

		drop(families);

		return Ok(());
	}

	pub(super) fn families(&self) -> MutexGuard<'_, Families> {
		// Each change is one insert or removal, so a panic leaves it usable.
		return self.families.lock().unwrap_or_else(PoisonError::into_inner);
	}

	/// Saves the statements of `session` after what is kept of the family under `top`.
	fn save_family(
		&self,
		families: &mut Families,
		top: &SessionIdentifier,
		session: &SessionIdentifier,
		statements: Statements,
	) -> Result<(), StoreError> {
		let kept = families.kept.remove(top);
		let failed_before = kept.is_some();

		// Most writes find nothing kept.
		let all = match kept {
			Some(mut kept) => {
				kept.follow_with(statements, session);
				kept
			}
			None => statements,
		};

		let saved = self.run(&all.0);
		let session = ("session", Detail::Session(session));

		match &saved {
			Ok(()) if failed_before => self.events().write("write-works", &[session]),
			Ok(()) => {}
			Err(error) => {
				if !failed_before {
					let code = ("code", Detail::Number(error.code().into()));

					self.events().write("write-failed", &[session, code]);
				}

				families.kept.insert(top.clone(), all);
				families.signal.notify_one();
			}
		}

		return saved;
	}

	/// Runs `statements` in one transaction.
	fn run<'a>(&self, statements: impl IntoIterator<Item = &'a Statement>) -> Result<(), StoreError> {
		let mut connection = self.lock();
		let transaction = connection.transaction()?;

		for Statement { text, parameters, .. } in statements {
			transaction.prepare_cached(text)?.execute(params_from_iter(parameters))?;
		}

		transaction.commit()?;
		drop(connection);

		return Ok(());
	}
}

/// A parameter of a statement that is a text.
pub(super) fn text(value: impl Into<String>) -> Value {
	return Value::Text(value.into());
}

/// A parameter of a statement that is a count, a place or a time.
pub(super) fn number(value: impl TryInto<i64>) -> Value {
	return Value::Integer(value.try_into().unwrap_or(i64::MAX));
}

#[cfg(test)]
mod tests {
	use super::DELETE_UPDATES;
	use super::INSERT_UPDATE;
	use super::Statements;
	use super::UPDATE_SEQUENCE;
	use super::number;
	use super::text;
	use jade_protocol::SessionIdentifier;

	const ENTRY: &str = "an entry at its place";

	/// The numbers of the statements `text` after 100 writes on a full disk. Each has an
	/// update, an entry of two that grow, and lets all but the last 10 updates go. The
	/// transcript is saved with the updates up to `saved`.
	fn kept_after_100_writes(text_of: &str, saved: u64) -> Vec<Option<i64>> {
		let session = SessionIdentifier::new("session");
		let mut kept = Statements::default();

		for sequence in 1..=100_u64 {
			let mut later = Statements::default();

			later.add(INSERT_UPDATE, 0, [text("session"), number(sequence), text("{}")]);
			later.add(ENTRY, 2, [text("session"), number(sequence % 2), number(sequence)]);

			if sequence <= saved {
				later.add(UPDATE_SEQUENCE, 1, [text("session"), number(sequence)]);
			}

			later.add(DELETE_UPDATES, 1, [text("session"), number(sequence.saturating_sub(10))]);
			kept.follow_with(later, &session);
		}

		return kept
			.0
			.iter()
			.filter(|statement| return statement.text == text_of)
			.map(|statement| return statement.number_of(text_of, &session))
			.collect();
	}

	#[test]
	fn a_later_statement_takes_the_place_of_the_one_that_wrote_the_same() {
		assert_eq!(kept_after_100_writes(ENTRY, 100), [Some(1), Some(0)]);
		assert_eq!(kept_after_100_writes(DELETE_UPDATES, 100), [Some(90)]);
	}

	/// A message that still streams is not in the saved transcript, so its pieces stay.
	#[test]
	fn the_updates_that_the_database_would_let_go_are_not_kept() {
		let updates = |saved| return kept_after_100_writes(INSERT_UPDATE, saved);

		assert_eq!(updates(100), (91..=100).map(Some).collect::<Vec<_>>());
		assert_eq!(updates(40), (41..=100).map(Some).collect::<Vec<_>>());
	}
}
