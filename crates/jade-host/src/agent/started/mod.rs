//! What the host does with the sessions that an agent started (D-0160): their
//! reports wake it, and stopping, settling and deleting it reaches them.
//! `tools` has what the agent itself asks for.

use super::letter::Stopper;
use super::letter::Writer;
use super::letter::join;
use super::letter::message_line;
use super::letter::waiting_line;
use super::prompt::CheckedPrompt;
use super::record::SessionRecord;
use super::run::Request;
use super::sessions::Inner;
use super::sessions::Sessions;
use super::signs::SessionSign;
use crate::session_store::RequestFailure;
use jade_protocol::AgentToolMessageError;
use jade_protocol::MessageSender;
use jade_protocol::QueueContinueError;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionCancelStartedError;
use jade_protocol::SessionIdentifier;
use jade_protocol::method::reason::PromptTooLarge;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

mod tools;

/// How often the host tries to give an agent the reports that wait. The second
/// time is for an agent that ended just when it was to get them.
const DELIVERIES: usize = 2;

impl Sessions {
	/// Cancels the running turn of every session under `session`, at all levels, as
	/// [`cancel`](Self::cancel) does. The turn of `session` goes on.
	///
	/// The reports of those turns wait until the person goes on, who stops all of
	/// them to have quiet. So `session` pauses, and each one under it that waits for
	/// others.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub async fn cancel_started(&self, session: &SessionIdentifier) -> Result<(), SessionCancelStartedError> {
		let record = self.inner.record(session)?;

		self.stop_below(&record, Stopper::Person, Stopper::Person).await;

		return Ok(());
	}

	/// Stops every session under that of `record`, for `stopper`, and pauses each one
	/// that waits for others. For the session itself, `own` is the one who does it.
	async fn stop_below(&self, record: &SessionRecord, own: Stopper, stopper: Stopper) {
		// Held so that no start is between the entry in the index and its turn, which this would miss. One that waits for it
		// finds that its caller is stopped.
		let starts = self.inner.started_turns.lock().await;
		let below = record.below();

		// Before the first turn ends, so that its report finds the pause.
		record.pause_for_reports(own);

		for started in &below {
			started.pause_for_reports(stopper);
		}

		// From the top down, so that one that is stopped starts no other.
		for started in &below {
			// One that ended meanwhile, or whose agent did, has no turn to cancel.
			let _ = self.cancel_for(stopper, started.identifier()).await;
		}

		drop(starts);
		self.tell_above(record);
	}

	/// A turn of the session of `record` ended. When the session settled with that,
	/// those that it started settle too.
	pub(super) fn on_ended_turn(&self, record: &SessionRecord) {
		self.inner.release(record);
		self.tell_above(record);
	}

	/// Something changed in the session of `record` that those above it can wait for.
	/// Each of them gets the reports that are ready now, or settles when the person
	/// settled it and nothing goes on under it any more.
	///
	/// It goes up to the top, because a session that waits for none any more has a
	/// report itself.
	pub(super) fn tell_above(&self, record: &SessionRecord) {
		let mut above = record.parent();

		// All of them are gone when their project was removed.
		while let Some(session) = above.filter(|session| return self.inner.knows(session)) {
			above = session.parent();

			if session.look_for_reports() {
				self.wake(session);
			} else {
				self.inner.settle_when_done(&session);
			}
		}
	}

	/// The session of `record`, which another one started, has waited for the person
	/// for `waits`. Its parent gets a message that says so.
	pub(super) fn on_long_wait(&self, record: &Arc<SessionRecord>, waits: Duration) {
		let parent = record.parent().filter(|parent| return parent.hears_others());

		let Some((parent, request)) = parent.zip(record.pending_request()) else {
			return;
		};

		let sessions = self.clone();
		let line = waiting_line(&record.details(), waits);
		let from = record.identifier().clone();

		tokio::spawn(async move {
			// A parent that cannot take it sees the state of the session in its list.
			let _ = sessions.write_to(&parent, &from, &line, &request).await;
		});
	}

	/// Gives the agent of `parent` the reports that wait, in a task of its own,
	/// because the agent may have to start first.
	///
	/// A host that is about to stop starts nothing. The reports are in the database,
	/// and the next host has them.
	pub(super) fn wake(&self, parent: Arc<SessionRecord>) {
		let sessions = self.clone();

		parent.write_event("wake", &[]);

		tokio::spawn(async move {
			let Ok(_start) = sessions.inner.starts.begin() else {
				return;
			};

			let _waking = parent.waking.lock().await;

			// No agent can take them, and that is no fault that the person has to see.
			sessions.inner.runtime.wait().await;

			if sessions.inner.is_off(&parent) {
				parent.pause_for_reports(Stopper::Person);
				sessions.tell_above(&parent);

				return;
			}

			if let Err(error) = sessions.deliver_reports(&parent).await
				&& sessions.inner.knows(&parent)
			{
				parent.write_event("wake-failed", &[]);
				parent.hold_reports(format!(
					"the reports of other sessions wait, because the agent did not start: {error}"
				));
				sessions.inner.settle_when_done(&parent);
				sessions.tell_above(&parent);
			}
		});
	}

	async fn deliver_reports(&self, parent: &SessionRecord) -> Result<(), RequestFailure<QueueContinueError>> {
		for _ in 0..DELIVERIES {
			// Another turn started meanwhile, after which the reports go by themselves, or the person stopped it.
			if !parent.look_for_reports() {
				return Ok(());
			}

			let (reply, taken) = oneshot::channel();

			self.ask_agent(parent.identifier(), Request::TakeReports { reply }).await?;

			if taken.await.is_ok() {
				return Ok(());
			}

			// The agent ends, and the next one starts once this one is gone.
			if let Some(mut run) = self.inner.run(parent.identifier()) {
				run.wait().await;
			}
		}

		return Err(RequestFailure::rejected(super::sessions::not_open(parent.identifier())));
	}

	/// Sends `text` to the session of `to`, as a message of the session `from` with
	/// `line` over it. Returns whether it waits in the queue.
	async fn write_to(
		&self,
		to: &SessionRecord,
		from: &SessionIdentifier,
		line: &str,
		text: &str,
	) -> Result<bool, RequestFailure<AgentToolMessageError>> {
		let sender = MessageSender::new(from.clone(), SenderPurpose::Message);
		let prompt = CheckedPrompt::from_session(join(line, text), sender).map_err(RequestFailure::rejected)?;

		return self
			.send_prompt(to.identifier(), prompt)
			.await
			.map(|result| return result.queued);
	}
}

impl Inner {
	/// Whether the session of `record` is still in the index.
	fn knows(&self, record: &SessionRecord) -> bool {
		return self.record(record.identifier()).is_ok();
	}

	/// Settles the session of `record`, and those under it with it. While something
	/// goes on there, it only marks the session, which then settles when that ended.
	pub(super) fn settle(&self, record: &SessionRecord) {
		record.settle();
		self.release(record);
	}

	/// Settles the session of `record`, which the person deleted, and every one under
	/// it, each when its turn ends. None reports, because nobody would read it, and
	/// none starts anything more.
	pub(super) fn settle_deleted(&self, record: &SessionRecord) {
		// First, so that the agent starts nothing that the loop does not see.
		record.settle_deleted();
		// One that was settled before says nothing by itself.
		self.storage.signs.tell(record.identifier(), SessionSign::Deleted);

		for started in record.started() {
			record.forget_reports_of(&started);
			self.settle_deleted(&started);
		}

		self.release(record);
	}

	/// Settles `started` when the person deleted the session of `caller` while its
	/// agent gave `started` a turn.
	fn settle_after_delete(&self, caller: &SessionRecord, started: &SessionRecord) {
		if caller.is_deleted() {
			caller.forget_reports_of(started);
			self.settle_deleted(started);
		}
	}

	/// Settles a session that waited for those that it started, once nothing of
	/// them is to come.
	fn settle_when_done(&self, record: &SessionRecord) {
		if record.settle_when_done() {
			self.release(record);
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

/// The prompt of a message that the session `from` writes to `to`, one that it
/// started or the one that started it.
fn letter(
	from: &SessionRecord,
	to: &SessionRecord,
	writer: Writer,
	text: &str,
) -> Result<CheckedPrompt, PromptTooLarge> {
	let sender = MessageSender::new(from.identifier().clone(), SenderPurpose::Message);
	let line = message_line(&from.details(), writer, to.count_awaited() > 0);

	return CheckedPrompt::from_session(join(&line, text), sender);
}
