//! What the host does with the sessions that an agent started (D-0160).

use super::record::SessionRecord;
use super::run::Request;
use super::sessions::Inner;
use super::sessions::Sessions;
use jade_protocol::SessionCancelStartedError;
use jade_protocol::SessionIdentifier;

impl Sessions {
	/// Cancels the running turn of every session that the agent of `session`
	/// started, as [`cancel`](Self::cancel) does. The turn of `session` goes on.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub async fn cancel_started(&self, session: &SessionIdentifier) -> Result<(), SessionCancelStartedError> {
		let record = self.inner.record(session)?;

		for started in record.started() {
			// One that ended meanwhile, or whose agent did, has no turn to cancel.
			let _ = self.cancel(started.identifier()).await;
		}

		return Ok(());
	}
}

impl Inner {
	/// Settles the session of `record`, and those that its agent started with it.
	/// While one of them works, it only marks the session, which then settles when
	/// the last one ends.
	pub(super) fn settle(&self, record: &SessionRecord) {
		record.settle();
		self.release(record);
	}

	/// Settles the session of `record` whatever those that it started do. Each of
	/// them settles too, when its turn ends.
	pub(super) fn settle_with_started(&self, record: &SessionRecord) {
		for started in record.started() {
			self.settle(&started);
		}

		record.settle_alone();
		self.release(record);
	}

	/// The session of `record` came to rest. When it settled with that, those that
	/// it started settle too, and so does its parent when it waited for this one.
	pub(super) fn rested(&self, record: &SessionRecord) {
		self.release(record);

		if let Some(parent) = record.parent()
			&& parent.settle_when_done()
		{
			self.release(&parent);
		}
	}

	/// Ends the agent of a session that settled, and settles those that it
	/// started. Does nothing for one that is not settled.
	fn release(&self, record: &SessionRecord) {
		if !record.is_settled() {
			return;
		}

		if let Some(run) = self.run(record.identifier()) {
			let _ = run.send(Request::Settled);
		}

		for started in record.started() {
			self.settle(&started);
		}
	}
}
