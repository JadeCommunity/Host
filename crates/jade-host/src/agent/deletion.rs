//! How the person deletes a session (T-0163), with every one under it: their agents end,
//! and then one write takes all of them out of the database.
//!
//! Until that write nothing is gone. A host that crashes before it still has every
//! session, and one that crashes after it has none of them. When the database cannot be
//! written, the sessions stay and only their agents are gone.
//!
//! The histories that the agents keep stay, because no plugin deletes there (D-0080), and
//! so do the folders in which they worked.

use super::record::SessionRecord;
use super::run::Request;
use super::sessions::Sessions;
use crate::event_log::Detail;
use crate::session_store::DeletedSession;
use crate::session_store::RequestFailure;
use jade_protocol::SessionDeleteError;
use jade_protocol::SessionDeleteOutcome;
use jade_protocol::SessionDeleteParameters;
use jade_protocol::SessionDeleteResult;
use jade_protocol::SessionDeletion;
use jade_protocol::SessionIdentifier;
use jade_protocol::method::reason::DeletionNotAgreed;
use std::sync::Arc;
use tokio::sync::MutexGuard;

impl Sessions {
	/// Deletes a session and every one under it, after the person agreed to that. It
	/// returns once their agents ended and nothing has them any more.
	///
	/// A session that started this one and waits for it hears of it once, in the place of
	/// its report.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when more goes with it than the person
	/// agreed to, and when the database cannot be written. The sessions stay then.
	pub async fn delete(
		&self,
		parameters: &SessionDeleteParameters,
	) -> Result<SessionDeleteResult, RequestFailure<SessionDeleteError>> {
		let _deleting = self.inner.deleting.lock().await;
		let record = self.inner.record(&parameters.session).map_err(RequestFailure::rejected)?;
		let family = self.begin_deletion(&record, parameters.agreed).await?;

		// The transcript can say that the parent waits. A session that cannot be read can be deleted all the same.
		let _ = record.load();

		let parent = record.parent().filter(|_| return record.is_owed());
		let deleted = DeletedSession { session: record.identifier().clone(), title: record.details().title };

		// Held until the sessions are gone, so that no agent starts for one of them.
		let starting = self.end_agents(&family).await;

		let identifiers: Vec<SessionIdentifier> =
			family.iter().map(|session| return session.identifier().clone()).collect();

		let told = parent.as_ref().map(|parent| return (parent.identifier(), &deleted));
		let written = self.inner.storage.store.delete_sessions(&identifiers, told);

		if let Err(error) = written {
			for session in &family {
				session.end_deletion();
			}

			drop(starting);

			// What ended meanwhile is a report again.
			for session in family.iter().rev() {
				self.tell_above(session);
			}

			return Err(error.into());
		}

		record.write_event(
			"session-deleted",
			&[("sessions", Detail::Number(i64::try_from(family.len()).unwrap_or(i64::MAX)))],
		);

		let is_told = parent.is_some();

		if let Some(parent) = record.parent() {
			parent.forget_started(&record, is_told.then_some(deleted));
		}

		self.inner.forget_sessions(&family);
		drop(starting);
		self.tell_above(&record);

		return Ok(SessionDeleteResult { outcome: SessionDeleteOutcome::Deleted });
	}

	/// The session of `record` and every one under it, each after the one that started it,
	/// when the person `agreed` to delete that. None of them gives work to another one or
	/// wakes it from then on.
	async fn begin_deletion(
		&self,
		record: &Arc<SessionRecord>,
		agreed: Option<SessionDeletion>,
	) -> Result<Vec<Arc<SessionRecord>>, RequestFailure<SessionDeleteError>> {
		// Held so that no session is about to start under them. An agent that waits for it finds that its session goes.
		let starts = self.inner.started_turns.lock().await;
		let below = record.below();
		let working = below.iter().filter(|session| return session.works()).count();

		let deletion = SessionDeletion {
			works: record.works(),
			started: u64::try_from(below.len()).unwrap_or(u64::MAX),
			started_working: u64::try_from(working).unwrap_or(u64::MAX),
		};

		if !agreed.is_some_and(|agreed| return agreed.covers(&deletion)) {
			return Err(RequestFailure::rejected(DeletionNotAgreed { deletion }));
		}

		let mut family = Vec::with_capacity(below.len() + 1);

		family.push(Arc::clone(record));
		family.extend(below);

		for session in &family {
			session.begin_deletion();
		}

		drop(starts);

		return Ok(family);
	}

	/// Ends the agents of `family` side by side, and returns once their processes ended.
	/// None starts again while the result is held.
	async fn end_agents<'family>(&self, family: &'family [Arc<SessionRecord>]) -> Vec<MutexGuard<'family, ()>> {
		let mut starting = Vec::with_capacity(family.len());

		// A start in progress finishes first.
		for session in family {
			starting.push(session.starting.lock().await);
		}

		let mut runs: Vec<_> = family
			.iter()
			.filter_map(|session| return self.inner.run(session.identifier()))
			.collect();

		for run in &runs {
			// One that leaves by itself takes nothing more.
			let _ = run.send(Request::Close);
		}

		for run in &mut runs {
			run.wait().await;
		}

		return starting;
	}
}
