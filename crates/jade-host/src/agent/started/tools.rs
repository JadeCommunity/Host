//! The tools that `jade mcp` offers to an agent (D-0160). None of them waits for
//! another session: a wait holds the turn, and each one that ends without a result
//! is paid with the whole context (T-0198).

use super::letter;
use crate::agent::letter::Stopper;
use crate::agent::letter::Writer;
use crate::agent::letter::brief_line;
use crate::agent::letter::join;
use crate::agent::prompt::CheckedPrompt;
use crate::agent::record::SessionRecord;
use crate::agent::sessions::Inner;
use crate::agent::sessions::NewSession;
use crate::agent::sessions::Sessions;
use crate::agent::sessions::check_offered;
use crate::session_store::RequestFailure;
use crate::session_store::SessionPick;
use jade_protocol::AgentToolIntroduceError;
use jade_protocol::AgentToolIntroduceResult;
use jade_protocol::AgentToolListError;
use jade_protocol::AgentToolListResult;
use jade_protocol::AgentToolMessageError;
use jade_protocol::AgentToolMessageParameters;
use jade_protocol::AgentToolMessageResult;
use jade_protocol::AgentToolParameters;
use jade_protocol::AgentToolReadError;
use jade_protocol::AgentToolReadParameters;
use jade_protocol::AgentToolReadResult;
use jade_protocol::AgentToolStartError;
use jade_protocol::AgentToolStartParameters;
use jade_protocol::AgentToolStartResult;
use jade_protocol::AgentToolStopError;
use jade_protocol::AgentToolStopParameters;
use jade_protocol::AgentToolStopResult;
use jade_protocol::MessageSender;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionPromptError;
use jade_protocol::SessionSecret;
use jade_protocol::method::reason::CallerNotFound;
use jade_protocol::method::reason::NameEmpty;
use jade_protocol::method::reason::ParentUnavailable;
use jade_protocol::method::reason::SessionNotStartedByCaller;
use jade_protocol::method::reason::SessionStartFailed;
use jade_protocol::method::reason::StartedLimitReached;
use jade_protocol::method::reason::TurnStopped;
use jade_protocol::method::reason::UnfinishedLimitReached;
use std::sync::Arc;

/// The most sessions under one of a person that have not finished, at all levels
/// together. It stops a tree whose sessions start others without an end, which
/// neither the limit of those that work at once nor the count of the wakes does. A
/// run of 8 at once is far below it.
const MAXIMUM_UNFINISHED: usize = 100;

impl Sessions {
	/// The session whose agent has the secret.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has it.
	pub fn introduce(
		&self,
		parameters: &AgentToolParameters,
	) -> Result<AgentToolIntroduceResult, AgentToolIntroduceError> {
		let details = self.inner.caller(&parameters.secret)?.details();

		return Ok(AgentToolIntroduceResult { session: details.identifier, parent: details.parent });
	}

	/// Starts a session of the agent of the caller, in its project and its folder,
	/// and sends it the brief. Returns once the agent of the new session runs and
	/// the brief is on its way.
	///
	/// The session gets the model and the effort of the caller unless
	/// `parameters` name others, and always its permission mode, so it never does
	/// more without asking than the caller does (D-0160). It can start others itself.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has the secret, when as many started sessions
	/// work as the host lets, when too many of the tree of the caller have not
	/// finished, when the turn of the caller was stopped, when the title is empty, when the brief is too long, when the agent does not offer the
	/// model or the effort, when the folder of the project is gone, when the agent
	/// does not start, and when the host stops.
	pub async fn start_session(
		&self,
		parameters: AgentToolStartParameters,
	) -> Result<AgentToolStartResult, AgentToolStartError> {
		let AgentToolStartParameters { secret, title, brief, model, effort } = parameters;

		let caller = self.inner.caller(&secret)?;
		let details = caller.details();

		// The person sees the title in one line of the list.
		let title = title.split_whitespace().collect::<Vec<_>>().join(" ");

		if title.is_empty() {
			return Err(NameEmpty {}.into());
		}

		let sender = MessageSender::new(details.identifier.clone(), SenderPurpose::Brief);
		let prompt = CheckedPrompt::from_session(join(&brief_line(&details), &brief), sender)?;

		let runtime = self.inner.runtime.wait().await;
		let _start = self.inner.starts.begin()?;

		// Held until the turn shows in the index, so that two at once cannot both take the last place.
		let room = self.inner.started_turns.lock().await;

		self.inner.check_room(&caller)?;
		check_unfinished(&caller)?;
		check_goes_on(&caller)?;

		let models = runtime.statuses.models(&details.agent);
		let is_chosen = model.is_some() || effort.is_some();
		let pick = caller.pick_for_started(model, effort, &models);

		if let (true, SessionPick { model: Some(choice), .. }) = (is_chosen, &pick) {
			check_offered(&models, &details.agent, choice)?;
		}

		let plugin = runtime.check_agent(&details.agent).await?;

		let session = NewSession {
			agent: details.agent,
			project: details.project,
			title: Some(title),
			plugin,
			folder: Some(caller.folder().to_path_buf()),
			pick,
			worktrees: Vec::new(),
		};

		let record = self.add_session(session, Some(&caller)).await;
		let session = record.identifier().clone();
		let sent = self.send_prompt::<SessionPromptError>(&session, prompt).await;

		drop(room);

		if let Err(error) = sent {
			let problem = record
				.details()
				.error
				.map_or_else(|| return error.to_string(), |error| return error.message);

			// Nobody waits for it, and the person sees what went wrong.
			caller.forget_reports_of(&record);
			self.inner.settle(&record);

			return Err(SessionStartFailed { session, problem }.into());
		}

		self.inner.settle_after_delete(&caller, &record);

		return Ok(AgentToolStartResult { session });
	}

	/// Sends a text to a session that the caller started, or to the one that
	/// started the caller.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has the secret, when the turn of the caller was
	/// stopped, when the caller did not start the session, when nobody started the caller or the person settled or deleted
	/// that session, when the text would start a turn and as many started sessions work
	/// as the host lets, when the text is too long, when the queue is full, when the
	/// agent of the session cannot start, when the database cannot be read, and when the
	/// host stops.
	pub async fn write_message(
		&self,
		parameters: AgentToolMessageParameters,
	) -> Result<AgentToolMessageResult, RequestFailure<AgentToolMessageError>> {
		let AgentToolMessageParameters { secret, session, text } = parameters;
		let caller = self.inner.caller(&secret).map_err(RequestFailure::rejected)?;

		check_goes_on(&caller).map_err(RequestFailure::rejected)?;

		let Some(session) = session else {
			let parent = caller
				.parent()
				.filter(|parent| return parent.hears_others())
				.ok_or_else(|| return RequestFailure::rejected(ParentUnavailable {}))?;

			let prompt = letter(&caller, &parent, Writer::Started, &text).map_err(RequestFailure::rejected)?;
			let result = self.send_prompt(parent.identifier(), prompt).await?;

			return Ok(AgentToolMessageResult { queued: result.queued });
		};

		let started = started_by(&caller, &session).map_err(RequestFailure::rejected)?;
		let prompt = letter(&caller, &started, Writer::Parent, &text).map_err(RequestFailure::rejected)?;

		// Only a text that starts a turn needs room. One that waits goes after a turn that counts already.
		let room = self.inner.started_turns.lock().await;

		if !started.works() {
			self.inner.check_room(&caller).map_err(RequestFailure::rejected)?;
		}

		check_goes_on(&caller).map_err(RequestFailure::rejected)?;

		let result = self.send_prompt(&session, prompt).await?;
		drop(room);

		self.inner.settle_after_delete(&caller, &started);

		return Ok(AgentToolMessageResult { queued: result.queued });
	}

	/// The sessions that the caller started.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has the secret.
	pub fn list_started(&self, parameters: &AgentToolParameters) -> Result<AgentToolListResult, AgentToolListError> {
		let caller = self.inner.caller(&parameters.secret)?;
		let (settled, others): (Vec<_>, Vec<_>) =
			caller.started().into_iter().partition(|session| return session.is_settled());

		return Ok(AgentToolListResult {
			sessions: others.iter().map(|session| return session.for_parent()).collect(),
			settled: u64::try_from(settled.len()).unwrap_or(u64::MAX),
		});
	}

	/// The last messages of a session that the caller started.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has the secret, when the caller did not start the
	/// session, and when the database cannot be read.
	pub fn read_started(
		&self,
		parameters: &AgentToolReadParameters,
	) -> Result<AgentToolReadResult, RequestFailure<AgentToolReadError>> {
		let caller = self.inner.caller(&parameters.secret).map_err(RequestFailure::rejected)?;
		let started = started_by(&caller, &parameters.session).map_err(RequestFailure::rejected)?;

		started.load()?;

		let count = usize::try_from(parameters.messages).unwrap_or(usize::MAX);

		return Ok(AgentToolReadResult { messages: started.last_messages(count) });
	}

	/// Stops a session that the caller started, and every one under it. Its report does
	/// not come, because the caller knows how it ended.
	///
	/// # Errors
	///
	/// Fails when no agent that runs has the secret, and when the caller did not
	/// start the session.
	pub async fn stop_started(
		&self,
		parameters: &AgentToolStopParameters,
	) -> Result<AgentToolStopResult, AgentToolStopError> {
		let caller = self.inner.caller(&parameters.secret)?;
		let started = started_by(&caller, &parameters.session)?;

		if !caller.forget_work_of(&started) {
			return Ok(AgentToolStopResult { stopped: false });
		}

		// First, so that it starts no other. One that only waits has no turn to cancel.
		let _ = self.cancel_for(Stopper::Parent, &parameters.session).await;

		self.stop_below(&started, Stopper::Parent, Stopper::Above).await;

		return Ok(AgentToolStopResult { stopped: true });
	}
}

impl Inner {
	/// The session whose agent has `secret`. An agent whose session the person
	/// deleted gets nothing more, also in the rest of its turn.
	fn caller(&self, secret: &SessionSecret) -> Result<Arc<SessionRecord>, CallerNotFound> {
		return self
			.session_of(secret)
			.and_then(|session| return self.record(&session).ok())
			.filter(|record| return !record.is_deleted())
			.ok_or(CallerNotFound {});
	}

	/// Checks that one more started session can have a turn, to which `caller` gives
	/// work. The place of a started caller is free for it, because the caller ends its
	/// turn to wait. Without that, nobody could answer a question or start a session
	/// from below when all places are taken.
	fn check_room(&self, caller: &SessionRecord) -> Result<(), StartedLimitReached> {
		let maximum = self.settings.started_at_once();
		let freed = u64::from(caller.parent().is_some() && caller.works());

		if self.storage.index.working_started() >= maximum.saturating_add(freed) {
			return Err(StartedLimitReached { maximum });
		}

		return Ok(());
	}
}

/// Checks that not too many sessions under the one of the person have finished
/// nothing yet, with all that `caller` and the others there started.
fn check_unfinished(caller: &Arc<SessionRecord>) -> Result<(), UnfinishedLimitReached> {
	let mut top = Arc::clone(caller);

	while let Some(parent) = top.parent() {
		top = parent;
	}

	if top.count_unfinished_below() >= MAXIMUM_UNFINISHED {
		return Err(UnfinishedLimitReached { maximum: u64::try_from(MAXIMUM_UNFINISHED).unwrap_or(u64::MAX) });
	}

	return Ok(());
}

/// Checks that nobody stopped the turn of `caller`, whose agent can go on for a
/// moment, and calls that waited longer.
fn check_goes_on(caller: &SessionRecord) -> Result<(), TurnStopped> {
	return if caller.is_stopped() { Err(TurnStopped {}) } else { Ok(()) };
}

/// The session `session`, when the agent of `caller` started it.
fn started_by(
	caller: &SessionRecord,
	session: &SessionIdentifier,
) -> Result<Arc<SessionRecord>, SessionNotStartedByCaller> {
	return caller
		.started()
		.into_iter()
		.find(|started| return started.identifier() == session)
		.ok_or_else(|| return SessionNotStartedByCaller { session: session.clone() });
}
