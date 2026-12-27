use super::identifier::now;
use super::identifier::random_identifier;
use super::identity::AgentAccess;
use super::identity::AgentIdentity;
use super::letter::Stopper;
use super::options::SessionOptions;
use super::process::AgentProcess;
use super::prompt::CheckedPrompt;
use super::record::SessionRecord;
use super::record::Storage;
use super::run::Answer;
use super::run::PromptNotTaken;
use super::run::Request;
use super::run::Run;
use super::run::RunHandle;
use super::signs::SessionSign;
use super::starts::Starts;
use super::title::is_untitled;
use super::title::title_for;
use super::worktrees::Places;
use super::worktrees::PlannedFolder;
use super::worktrees::interrupt_worktrees;
use super::worktrees::plan_worktrees;
use crate::agent_status::AgentStatuses;
use crate::environment::HostEnvironment;
use crate::event_log::Detail;
use crate::event_log::yes_or_no;
use crate::files::check_mentions;
use crate::plugin::AgentDeclaration;
use crate::plugin::Availability;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::plugin::SessionStart;
use crate::session_store::RequestFailure;
use crate::session_store::SessionIndex;
use crate::session_store::SessionPick;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredSession;
use crate::settings::HostSettings;
use crate::socket::Topic;
use crate::state::DIRECTORY_MODE;
use crate::worktree::Stop;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentModel;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::AgentState;
use jade_protocol::Answerer;
use jade_protocol::HostSessions;
use jade_protocol::ModelChoice;
use jade_protocol::PermissionAnswerError;
use jade_protocol::PermissionAnswerParameters;
use jade_protocol::ProjectIdentifier;
use jade_protocol::PromptContent;
use jade_protocol::PromptImage;
use jade_protocol::QuestionAnswerError;
use jade_protocol::QuestionAnswerParameters;
use jade_protocol::QueueContinueError;
use jade_protocol::QueueEditError;
use jade_protocol::QueueEditParameters;
use jade_protocol::QueueMoveError;
use jade_protocol::QueueMoveParameters;
use jade_protocol::QueueRemoveError;
use jade_protocol::QueueSendNowError;
use jade_protocol::QueuedContent;
use jade_protocol::QueuedPromptParameters;
use jade_protocol::Session;
use jade_protocol::SessionBringBackError;
use jade_protocol::SessionCancelError;
use jade_protocol::SessionCloseError;
use jade_protocol::SessionCreateError;
use jade_protocol::SessionCreateParameters;
use jade_protocol::SessionDeleteError;
use jade_protocol::SessionDeleteOutcome;
use jade_protocol::SessionDeleteResult;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::SessionOpenError;
use jade_protocol::SessionPromptError;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionReadImageError;
use jade_protocol::SessionReadImageParameters;
use jade_protocol::SessionSecret;
use jade_protocol::SessionSetConfigurationOptionError;
use jade_protocol::SessionSetConfigurationOptionParameters;
use jade_protocol::SessionSettleError;
use jade_protocol::SessionState;
use jade_protocol::SessionWorktree;
use jade_protocol::WorktreeState;
use jade_protocol::method::MethodError;
use jade_protocol::method::reason::AgentNotFound;
use jade_protocol::method::reason::AgentNotReady;
use jade_protocol::method::reason::HostStopping;
use jade_protocol::method::reason::ImageNotFound;
use jade_protocol::method::reason::ModeNotOffered;
use jade_protocol::method::reason::ModelNotOffered;
use jade_protocol::method::reason::ProjectFolderMissing;
use jade_protocol::method::reason::ProjectNotFound;
use jade_protocol::method::reason::QueueFull;
use jade_protocol::method::reason::SessionNotFound;
use jade_protocol::method::reason::SessionNotOpen;
use jade_protocol::method::reason::SessionsWorking;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs::DirBuilder;
use std::io;
use std::iter::successors;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::SetOnce;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tokio::time::sleep;
use tokio::time::timeout;

/// How long [`Sessions::shutdown`] waits, beyond the grace of the agents, for
/// their tasks to end.
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(2);

/// How long after a write that failed the host tries again.
const SAVE_AGAIN: Duration = Duration::from_secs(1);

/// The sessions of a host and the agents that run them (D-0080).
///
/// The session store keeps the index and the transcripts (T-0011), so the
/// sessions outlive the host, and an agent starts when a session gets a
/// prompt. Clones share the sessions.
///
/// Dropping the last clone ends every agent, and so does
/// [`shutdown`](Self::shutdown), which also ends the running turns as the
/// host stopping (D-0042).
#[derive(Clone)]
pub struct Sessions {
	pub(super) inner: Arc<Inner>,
}

pub(super) struct Inner {
	/// What runs the agents. A request that starts one waits for it.
	pub runtime: SetOnce<AgentRuntime>,

	/// Holds the folder of each session without a project, named after the
	/// session.
	session_folders: PathBuf,

	pub options: SessionOptions,

	/// What a person sets for the host, such as how many started sessions work at
	/// once.
	pub settings: Arc<HostSettings>,

	pub storage: Storage,
	records: Mutex<HashMap<SessionIdentifier, Arc<SessionRecord>>>,
	runs: Mutex<HashMap<SessionIdentifier, RunHandle>>,
	pub starts: Starts,

	/// Held while a turn of a started session starts, until it shows in the index.
	pub started_turns: tokio::sync::Mutex<()>,

	/// How many times each plugin lost its instance in a call of a session.
	plugin_failures: Mutex<HashMap<String, u64>>,

	/// Where worktrees are made now.
	pub places: Places,
}

/// What the agents of the sessions come from and run with.
pub struct AgentRuntime {
	pub plugins: Arc<PluginHost>,
	pub environment: Arc<HostEnvironment>,
	pub statuses: AgentStatuses,

	/// Where the agents find the host with `jade mcp` (T-0200). Without it, no
	/// agent can start another.
	pub access: Option<AgentAccess>,
}

/// A session that enters the index, before its agent runs.
pub(super) struct NewSession {
	pub agent: AgentIdentifier,
	pub project: Option<ProjectIdentifier>,
	pub title: Option<String>,

	/// The plugin that drives the session.
	pub plugin: String,

	/// The folder where the agent runs, or nothing for a folder of its own.
	pub folder: Option<PathBuf>,

	/// What the agent starts with.
	pub pick: SessionPick,

	pub worktrees: Vec<SessionWorktree>,
}

impl Sessions {
	/// The sessions of [`load`](Self::load), whose agents run with `runtime`.
	///
	/// # Errors
	///
	/// Fails as `load` does.
	pub fn new(
		runtime: AgentRuntime,
		session_folders: PathBuf,
		options: SessionOptions,
		settings: Arc<HostSettings>,
		store: Arc<SessionStore>,
	) -> Result<Self, StoreError> {
		let sessions = Self::load(session_folders, options, settings, store)?;
		sessions.run_agents_with(runtime);

		return Ok(sessions);
	}

	/// The sessions of `store`, whose agents run in the folders of the projects
	/// of `store`. A session without a project gets a folder of its own in
	/// `session_folders` (D-0143), which is an absolute path.
	///
	/// The sessions can be read at once. An agent starts once
	/// [`run_agents_with`](Self::run_agents_with) says what it runs with, and
	/// what needs one waits until then.
	///
	/// No agent runs yet, so a session that worked when the host stopped is
	/// active. One that was to settle after that settles now, with those that it
	/// started, because nothing goes on there any more. A session that got its first prompt from a host that gave no
	/// titles gets its title now (T-0153). Nothing makes the worktrees of a session until
	/// its next prompt, and it says so when the host stopped in between (T-0248).
	///
	/// # Errors
	///
	/// Fails when the store cannot be read or written.
	pub fn load(
		session_folders: PathBuf,
		options: SessionOptions,
		settings: Arc<HostSettings>,
		store: Arc<SessionStore>,
	) -> Result<Self, StoreError> {
		let mut stored = store.sessions()?;
		let settling = settling(&stored);

		for session in &mut stored {
			let worked = session.details.state == SessionState::Working;

			let settles = settling.contains(&session.details.identifier);
			let is_interrupted = interrupt_worktrees(&store, &mut session.details)?;

			// A prompt that cannot be read leaves its session without a title. The
			// session shows the error when its transcript loads.
			let title = is_untitled(&session.details)
				.then(|| return store.first_prompt(&session.details.identifier).ok().flatten())
				.flatten()
				.and_then(|prompt| return title_for(&session.details, &prompt));

			if !worked && !settles && !is_interrupted && title.is_none() {
				continue;
			}

			if settles {
				session.details.state = SessionState::Settled;
				session.details.settles_after_turn = false;
			} else if worked {
				session.details.state = SessionState::Active;
			}

			if title.is_some() {
				session.details.title = title;
			}

			store.save_details(&session.details)?;
		}

		store
			.events()
			.write("host-started", &[("sessions", Detail::Number(i64::try_from(stored.len()).unwrap_or(i64::MAX)))]);

		let index = SessionIndex::new(stored.iter().map(|session| return session.details.clone()).collect());
		let storage = Storage { store, index, settings: Arc::clone(&settings), signs: Arc::default() };

		// Oldest first, as the store gives them.
		let started: Vec<(SessionIdentifier, SessionIdentifier)> = stored
			.iter()
			.filter_map(|session| {
				let Session { identifier, parent, .. } = &session.details;

				return parent.clone().map(|parent| return (parent, identifier.clone()));
			})
			.collect();

		let records: HashMap<SessionIdentifier, Arc<SessionRecord>> = stored
			.into_iter()
			.map(|session| {
				let identifier = session.details.identifier.clone();

				return (identifier, SessionRecord::restore(session, &storage));
			})
			.collect();

		for (parent, session) in &started {
			if let (Some(parent), Some(session)) = (records.get(parent), records.get(session)) {
				parent.add_started(session);
			}
		}

		let inner = Inner {
			runtime: SetOnce::new(),
			session_folders,
			options,
			settings,
			storage,
			records: Mutex::new(records),
			runs: Mutex::new(HashMap::new()),
			starts: Starts::default(),
			started_turns: tokio::sync::Mutex::new(()),
			plugin_failures: Mutex::new(HashMap::new()),
			places: Places::default(),
		};

		return Ok(Self { inner: Arc::new(inner) });
	}

	/// Says what the agents run with. Only the first call does it, inside a Tokio
	/// runtime.
	pub fn run_agents_with(&self, runtime: AgentRuntime) {
		if self.inner.runtime.set(runtime).is_ok() {
			tokio::spawn(look_for_silence(Arc::downgrade(&self.inner)));
			tokio::spawn(save_kept_writes(&self.inner.storage.store));
		}
	}

	/// Starts a session of `parameters.agent` in the folder of
	/// `parameters.project`, or in a new folder of its own when they name no
	/// project (D-0143), on the model of `parameters.model` and in the mode of
	/// `parameters.mode` when it names them, and returns it once its agent's
	/// process runs.
	///
	/// With worktrees to make, it returns at once, and they are made before the agent
	/// starts.
	///
	/// A failure after the checks, such as a plugin that fails or a program
	/// that does not start, does not fail the call: the session shows the
	/// error, and a client can open it again.
	///
	/// # Errors
	///
	/// Fails when no project has the identifier, when its folder is gone, when
	/// no loaded plugin drives the agent, when the agent's program is not on the
	/// host's PATH, when its plugin does not support the installed version, and
	/// when the agent's list does not offer the model and the effort (T-0078), or
	/// the mode (T-0152), when one of the worktrees is not possible, and when the host
	/// stops.
	pub async fn create(&self, parameters: &SessionCreateParameters) -> Result<Session, SessionCreateError> {
		let runtime = self.inner.runtime.wait().await;
		let _start = self.inner.starts.begin()?;

		let folder = parameters
			.project
			.as_ref()
			.map(|project| return self.inner.project_folder(project))
			.transpose()?;

		let (plugin, declaration) = runtime
			.find_agent(&parameters.agent)
			.ok_or_else(|| return AgentNotFound { agent: parameters.agent.clone() })?;

		runtime.check_ready(plugin, declaration, &parameters.agent).await?;

		if let Some(choice) = &parameters.model {
			check_offered(&runtime.statuses.models(&parameters.agent), &parameters.agent, choice)?;
		}

		if let Some(mode) = &parameters.mode
			&& !runtime.statuses.offers_mode(&parameters.agent, mode)
		{
			return Err(ModeNotOffered { agent: parameters.agent.clone(), mode: mode.clone() }.into());
		}

		// Last, because it asks git several times.
		let PlannedFolder { folder, worktrees } = plan_worktrees(runtime, folder, &parameters.worktrees).await?;

		let session = NewSession {
			agent: parameters.agent.clone(),
			project: parameters.project.clone(),
			title: None,
			plugin: plugin.manifest().identifier.clone(),
			folder,
			pick: SessionPick { model: parameters.model.clone(), mode: parameters.mode.clone() },
			worktrees,
		};

		return Ok(self.add_session(session, None).await.details());
	}

	/// Adds a session to the index, which the agent of `parent` started or a person,
	/// and starts its agent. A start that failed shows its error on the session. When it
	/// lacks a worktree, that is made after this returned, and its agent starts then.
	pub(super) async fn add_session(
		&self,
		session: NewSession,
		parent: Option<&Arc<SessionRecord>>,
	) -> Arc<SessionRecord> {
		let NewSession { agent, project, title, plugin, folder, pick, worktrees } = session;
		let lacks_worktree = worktrees.iter().any(|worktree| return worktree.state != WorktreeState::Ready);
		let identifier = SessionIdentifier::new(random_identifier());
		let folder = folder.unwrap_or_else(|| return self.inner.session_folders.join(identifier.as_str()));
		let created_at = now();

		let details = Session {
			identifier: identifier.clone(),
			agent,
			agent_session: None,
			project,
			parent: parent.map(|parent| return parent.identifier().clone()),
			title,
			state: SessionState::Active,
			waiting_for_person: false,
			settles_after_turn: false,
			queue_paused: false,
			woken_too_often: false,
			error: None,
			created_at,
			updated_at: created_at,
			lines_added: 0,
			lines_removed: 0,
			worktrees,
		};

		let record = self.inner.add_record(identifier, parent, || {
			return SessionRecord::create(details, plugin, folder, pick, &self.inner.storage);
		});

		if lacks_worktree {
			self.make_and_start(&record);

			return record;
		}

		let guard = record.starting.lock().await;

		// A client that saw the session in the index can have started its agent meanwhile, and a session has one.
		if self.inner.run(record.identifier()).is_none() {
			self.start(&record, None).await;
		}

		drop(guard);

		return record;
	}

	/// Returns a session of the index. Its transcript comes through its topic,
	/// from the host's cache, and no agent starts: the first prompt or change
	/// of option starts it (T-0011, T-0061). The configuration options show
	/// the values they had last, which the agent gets when it starts (T-0067).
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub fn open(&self, session: &SessionIdentifier) -> Result<Session, SessionOpenError> {
		let record = self.inner.record(session)?;

		return Ok(record.details());
	}

	/// Ends the agent of a session, and returns once its process ended. The
	/// session stays, and a client can open it again.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub async fn close(&self, session: &SessionIdentifier) -> Result<(), SessionCloseError> {
		self.inner.record(session)?;

		if let Some(mut run) = self.inner.run(session) {
			let _ = run.send(Request::Close);
			run.wait().await;
		}

		return Ok(());
	}

	/// Adds a prompt to the transcript and sends it to the agent. The turn runs
	/// after the call returns. When no agent runs the session, as after it was
	/// opened or after its agent ended, the agent starts first, resumes the
	/// agent's own session when the agent gave one, and gets the values of the
	/// session's configuration options before the prompt.
	///
	/// When the folder of a session without a project is gone, the host makes
	/// it again, empty. The host chose that folder, so the person could not
	/// bring it back, and the agent finds its own history by the same path.
	///
	/// While a turn runs, the prompt waits in the queue of the session (T-0021).
	/// Without a turn it goes at once, also when others wait in a paused queue: the
	/// person writes it knowing how the last turn ended, and those were written
	/// before.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the folder of its project
	/// is gone, when its agent cannot start, when the queue is full, when the host
	/// does not take an image or the length of the prompt (T-0022), when a mention names
	/// a path outside of where the session works (T-0168), when the database
	/// cannot be read, and when the host stops. An image fails the prompt before the
	/// agent starts.
	pub async fn prompt(
		&self,
		session: &SessionIdentifier,
		prompt: Vec<PromptContent>,
	) -> Result<SessionPromptResult, RequestFailure<SessionPromptError>> {
		let runtime = self.inner.runtime.wait().await;
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		for block in &prompt {
			if let PromptContent::Text(text) = block {
				check_mentions(text, record.folder()).map_err(RequestFailure::Rejected)?;
			}
		}

		// The images need the options of the session.
		record.load()?;

		let prompt = CheckedPrompt::check(prompt, || {
			return record.images_taken(&runtime.statuses.models(&record.details().agent));
		})
		.map_err(RequestFailure::rejected)?;

		return self.send_prompt(session, prompt).await;
	}

	/// Sends a prompt that the host checked to the agent of a session, which starts
	/// when none runs. The prompt of another session waits also while the queue is
	/// paused, unless its agent started this one.
	pub(super) async fn send_prompt<E>(
		&self,
		session: &SessionIdentifier,
		prompt: CheckedPrompt,
	) -> Result<SessionPromptResult, RequestFailure<E>>
	where
		E: MethodError
			+ From<SessionNotFound>
			+ From<SessionNotOpen>
			+ From<ProjectFolderMissing>
			+ From<AgentNotReady>
			+ From<HostStopping>
			+ From<QueueFull>,
	{
		let _start = self.inner.starts.begin().map_err(RequestFailure::rejected)?;
		let (reply, answer) = oneshot::channel();

		self.ask_agent(session, Request::Prompt { prompt, reply }).await?;

		return match answer.await {
			Ok(Ok(result)) => Ok(result),
			Ok(Err(PromptNotTaken::QueueFull(reason))) => Err(RequestFailure::rejected(reason)),
			Ok(Err(PromptNotTaken::NotOpen)) | Err(_) => Err(RequestFailure::rejected(not_open(session))),
		};
	}

	/// Replaces the content of a prompt that waits in the queue of a session
	/// (T-0021).
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the queue does not have the
	/// prompt, when the prompt does not have one of the images, when a mention names a path
	/// outside of where the session works, when the new content is too long, and when the
	/// database cannot be read.
	pub fn edit_queued_prompt(&self, parameters: &QueueEditParameters) -> Result<(), RequestFailure<QueueEditError>> {
		let record = self.inner.record(&parameters.session).map_err(RequestFailure::rejected)?;

		for block in &parameters.content {
			if let QueuedContent::Text(text) = block {
				check_mentions(text, record.folder()).map_err(RequestFailure::Rejected)?;
			}
		}

		record.load()?;

		return record.edit_queued_prompt(parameters).map_err(RequestFailure::Rejected);
	}

	/// Removes a prompt from the queue of a session, with its images.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the queue does not have the
	/// prompt, and when the database cannot be read.
	pub fn remove_queued_prompt(
		&self,
		parameters: &QueuedPromptParameters,
	) -> Result<(), RequestFailure<QueueRemoveError>> {
		let QueuedPromptParameters { session, message } = parameters;

		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		record.load()?;
		record.remove_queued_prompt(message).map_err(RequestFailure::rejected)?;
		// The session that wrote it can have waited for its report.
		self.tell_above(&record);

		return Ok(());
	}

	/// Moves a prompt of the queue of a session before another one, or to the
	/// end.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the queue does not have one of
	/// the prompts, and when the database cannot be read.
	pub fn move_queued_prompt(&self, parameters: &QueueMoveParameters) -> Result<(), RequestFailure<QueueMoveError>> {
		let record = self.inner.record(&parameters.session).map_err(RequestFailure::rejected)?;

		record.load()?;

		return record.move_queued_prompt(parameters).map_err(RequestFailure::rejected);
	}

	/// Sends a prompt of the queue before the others. A turn that runs is
	/// cancelled first, and the prompt goes when it ended. When no agent runs the
	/// session, the agent starts first, as for [`prompt`](Self::prompt).
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the queue does not have the
	/// prompt, when the folder of the project is gone, when the agent cannot
	/// start, when the model does not take an image of the prompt, when the
	/// database cannot be read, and when the host stops. The prompt stays in the
	/// queue, and the turn goes on.
	pub async fn send_now(&self, parameters: &QueuedPromptParameters) -> Result<(), RequestFailure<QueueSendNowError>> {
		let QueuedPromptParameters { session, message } = parameters;

		self.inner.runtime.wait().await;

		let _start = self.inner.starts.begin().map_err(RequestFailure::rejected)?;
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		record.load()?;
		// Without the prompt, no agent starts.
		record.check_queued(message).map_err(RequestFailure::rejected)?;

		let (reply, answer) = oneshot::channel();

		self.ask_agent(session, Request::SendNow { message: message.clone(), reply })
			.await?;

		return answer.await.map_err(|_| return RequestFailure::rejected(not_open(session)))?;
	}

	/// Lets the paused queue of a session go on. The first prompt goes at once,
	/// and an agent starts for it when none runs, or it goes when the running turn
	/// finished. A queue that is not paused stays as it is, and so does an empty
	/// one.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the folder of the project is
	/// gone, when the agent cannot start, when the model does not take an image of
	/// the first prompt, when the database cannot be read, also a session that has
	/// something to report, and when the host stops. The queue stays paused.
	pub async fn continue_queue(&self, session: &SessionIdentifier) -> Result<(), RequestFailure<QueueContinueError>> {
		self.inner.runtime.wait().await;

		let _start = self.inner.starts.begin().map_err(RequestFailure::rejected)?;
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		record.load()?;

		if !record.is_queue_paused() {
			return Ok(());
		}

		record.load_reports()?;

		if record.continue_empty_queue() {
			// Those above can wait for it again.
			self.tell_above(&record);

			return Ok(());
		}

		let (reply, answer) = oneshot::channel();

		self.ask_agent(session, Request::ContinueQueue { reply }).await?;

		return answer.await.map_err(|_| return RequestFailure::rejected(not_open(session)))?;
	}

	/// The bytes of an image of the transcript or of the queue of a session, which
	/// only name it (T-0022).
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the session has no image
	/// with the identifier, and when the database cannot be read.
	pub fn read_image(
		&self,
		parameters: &SessionReadImageParameters,
	) -> Result<PromptImage, RequestFailure<SessionReadImageError>> {
		let SessionReadImageParameters { session, image } = parameters;

		self.inner.record(session).map_err(RequestFailure::rejected)?;

		let stored = self.inner.storage.store.image(session, image)?.ok_or_else(|| {
			return RequestFailure::rejected(ImageNotFound { session: session.clone(), image: image.clone() });
		})?;

		return Ok(PromptImage { media_type: stored.media_type, data: BASE64_STANDARD.encode(stored.bytes) });
	}

	/// Asks the agent to cancel the running turn. The permission requests and
	/// questions that wait are cancelled at once, for every client, and the
	/// turn ends when the driver says the agent stopped (D-0080). The queue pauses
	/// then. With no turn running, it does nothing. While worktrees are made for the
	/// session, it ends their command, and a prompt that waits for them is refused.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, and when no agent runs it.
	pub async fn cancel(&self, session: &SessionIdentifier) -> Result<(), SessionCancelError> {
		return self.cancel_for(Stopper::Person, session).await;
	}

	/// Cancels as [`cancel`](Self::cancel) does, for `stopper`. The agent gives no more
	/// work to other sessions after this returns.
	pub(super) async fn cancel_for(
		&self,
		stopper: Stopper,
		session: &SessionIdentifier,
	) -> Result<(), SessionCancelError> {
		if self.inner.record(session)?.making.stop(Stop::Unwanted) {
			return Ok(());
		}

		let run = self.running::<SessionCancelError>(session)?;
		let (reply, answer) = oneshot::channel();

		run.send(Request::Cancel { stopper, reply })
			.map_err(|_| return not_open(session))?;
		answer.await.map_err(|_| return not_open(session))?;

		return Ok(());
	}

	/// Changes a configuration option of a session. The new options come
	/// through the topic of the session, when the driver gives them. When no
	/// agent runs the session, the agent starts first, as for a prompt, and the
	/// value is checked against the options the driver gave last.
	///
	/// With an effort, it returns once the agent runs with the model and the effort,
	/// and a prompt that comes meanwhile waits for that.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the folder of its project
	/// is gone, when its agent cannot start, when the agent does not run with the
	/// effort, when it ends before it does, when the driver gave no option
	/// with the identifier, when the value does not fit the option, when the database
	/// cannot be read, and when the host stops.
	pub async fn set_configuration_option(
		&self,
		parameters: SessionSetConfigurationOptionParameters,
	) -> Result<(), RequestFailure<SessionSetConfigurationOptionError>> {
		self.inner.runtime.wait().await;

		let _start = self.inner.starts.begin().map_err(RequestFailure::rejected)?;
		let session = &parameters.session;
		let (reply, answer) = oneshot::channel();
		let request =
			Request::Configure { option: parameters.option, value: parameters.value, effort: parameters.effort, reply };

		self.ask_agent(session, request).await?;

		return answer
			.await
			.map_err(|_| return RequestFailure::rejected(not_open(session)))?
			.map_err(RequestFailure::Rejected);
	}

	/// Answers a permission request of the agent of a session, for the client
	/// `by`. The first answer wins (D-0028): every client learns who answered,
	/// and the agent gets the answer after the call returns.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the session has no
	/// request with the identifier, when the request no longer waits, as after
	/// another answer, and when the request has no option with the identifier.
	pub async fn answer_permission(
		&self,
		parameters: PermissionAnswerParameters,
		by: Answerer,
	) -> Result<(), PermissionAnswerError> {
		let record = self.inner.record(&parameters.session)?;

		if let Some(run) = self.inner.run(&parameters.session) {
			let (reply, result) = oneshot::channel();
			let answer = Box::new(Answer::Permission { parameters: parameters.clone(), reply });

			if run.send(Request::Answer { answer, by: by.clone() }).is_ok()
				&& let Ok(result) = result.await
			{
				return result;
			}
		}

		// No agent runs the session, so no ask waits, and the record refuses
		// the answer.
		return record.answer(|requests| return requests.answer_permission(&parameters, by));
	}

	/// Answers a question of the agent of a session, for the client `by`. The
	/// first answer wins, as for a permission request.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when the session has no
	/// question with the identifier, when the question no longer waits, and
	/// when the answer does not fit the question.
	pub async fn answer_question(
		&self,
		parameters: QuestionAnswerParameters,
		by: Answerer,
	) -> Result<(), QuestionAnswerError> {
		let record = self.inner.record(&parameters.session)?;

		if let Some(run) = self.inner.run(&parameters.session) {
			let (reply, result) = oneshot::channel();
			let answer = Box::new(Answer::Question { parameters: parameters.clone(), reply });

			if run.send(Request::Answer { answer, by: by.clone() }).is_ok()
				&& let Ok(result) = result.await
			{
				return result;
			}
		}

		// No agent runs the session, so no ask waits, and the record refuses
		// the answer.
		return record.answer(|requests| return requests.answer_question(&parameters, by));
	}

	/// Marks a session as settled in the index (D-0069). When a turn runs, the
	/// session settles when the turn ends, and its details say so until then. The
	/// prompts of its queue run before that, and those of a paused queue wait in
	/// the settled session. A prompt and [`bring_back`](Self::bring_back) make it
	/// active again.
	///
	/// The agent of a settled session ends, because it takes memory and has nothing
	/// to do. The next prompt starts it again.
	///
	/// A session whose agent started others waits until nothing goes on under it, at
	/// any level, and all of them settle with it.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub fn settle(&self, session: &SessionIdentifier) -> Result<(), SessionSettleError> {
		let record = self.inner.record(session)?;

		self.inner.settle(&record);
		record.making.stop(Stop::Unwanted);
		self.tell_above(&record);

		return Ok(());
	}

	/// Makes a settled session active again, with no prompt and no agent
	/// (T-0146). A session that settles when its turn ends stays active then. On
	/// any other session it changes nothing.
	///
	/// A report that came while the session was settled wakes it now.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier.
	pub fn bring_back(&self, session: &SessionIdentifier) -> Result<(), SessionBringBackError> {
		let record = self.inner.record(session)?;

		record.bring_back();

		if record.look_for_reports() {
			self.wake(record);
		}

		return Ok(());
	}

	/// Deletes a session, after the person confirmed it (D-0041).
	///
	/// No plugin of M-0001 deletes from an agent's history (D-0080), so the
	/// agent keeps it, and the session settles instead: the result says so,
	/// and the cache stays. The prompts that wait go, because no agent has them,
	/// and none may run in a session that the person deleted. Every session under it
	/// settles too, each one when its turn ends.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, and when the database cannot be read.
	pub fn delete(
		&self,
		session: &SessionIdentifier,
	) -> Result<SessionDeleteResult, RequestFailure<SessionDeleteError>> {
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		record.load()?;
		record.empty_queue();
		self.inner.settle_deleted(&record);
		record.making.stop(Stop::Unwanted);
		self.tell_above(&record);

		return Ok(SessionDeleteResult { outcome: SessionDeleteOutcome::Settled });
	}

	/// Removes the sessions of a project, because the project is removed
	/// (D-0045). It ends their agents and returns once the processes ended,
	/// deletes the sessions and their transcripts from the host's cache and
	/// from the index, and returns how many it removed. The histories that
	/// the agents keep stay as they are.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub async fn remove_project_sessions(&self, project: &ProjectIdentifier) -> Result<usize, StoreError> {
		let records = self.inner.take_records_of(project);

		for record in &records {
			record.making.stop(Stop::Unwanted);

			// A start in progress finishes first, so no agent starts after this.
			let starting = record.starting.lock().await;

			if let Some(mut run) = self.inner.run(record.identifier()) {
				let _ = run.send(Request::Close);
				run.wait().await;
			}

			self.inner.lock_runs().remove(record.identifier());
			drop(starting);
		}

		let store = &self.inner.storage.store;

		store.forget(records.iter().map(|record| return record.identifier()));

		let count = store.delete_project_sessions(project)?;

		for record in &records {
			self.inner.storage.index.remove(record.identifier());
			self.inner.storage.signs.tell(record.identifier(), SessionSign::Removed);
		}

		return Ok(count);
	}

	/// The sessions of the index, with the sequence number of the topic
	/// `index` that they reflect.
	#[must_use]
	pub fn list(&self) -> SessionListResult {
		return self.inner.storage.index.list();
	}

	/// What happens to the sessions from now on. Only the first call gets it.
	pub(crate) fn follow_signs(&self) -> UnboundedReceiver<(SessionIdentifier, SessionSign)> {
		return self.inner.storage.signs.follow();
	}

	/// Whether the person deleted a session and nothing goes on in it.
	pub(crate) fn is_gone(&self, session: &SessionIdentifier) -> bool {
		return self
			.inner
			.record(session)
			.is_ok_and(|record| return record.is_deleted() && record.is_settled());
	}

	/// The folder where the agent of a session runs.
	pub(crate) fn folder(&self, session: &SessionIdentifier) -> Option<PathBuf> {
		return self
			.inner
			.record(session)
			.ok()
			.map(|record| return record.folder().to_path_buf());
	}

	/// The folders of the worktrees that a session got when it started.
	pub(crate) fn worktrees(&self, session: &SessionIdentifier) -> Vec<PathBuf> {
		return self.inner.record(session).map_or_else(
			|_| return Vec::new(),
			|record| {
				return record
					.details()
					.worktrees
					.into_iter()
					.map(|worktree| return PathBuf::from(worktree.folder))
					.collect();
			},
		);
	}

	/// The topic `index`, which starts with a snapshot of the sessions
	/// (D-0083).
	#[must_use]
	pub fn index_topic(&self) -> Topic {
		return self.inner.storage.index.topic().clone();
	}

	/// The topic of what the sessions under one do, which a client subscribes to as
	/// `started/<identifier>` (T-0200). It must be called inside a Tokio runtime.
	#[must_use]
	pub fn started_topic(&self, session: &SessionIdentifier) -> Option<Topic> {
		return self.inner.record(session).ok().map(|record| return record.started_topic());
	}

	/// The topic of a session, which a client subscribes to as
	/// `session/<identifier>`.
	#[must_use]
	pub fn topic(&self, session: &SessionIdentifier) -> Option<Topic> {
		return self.inner.record(session).ok().map(|record| return record.topic().clone());
	}

	/// The work that ends with the host (T-0158). A prompt that waits is none: a
	/// queue that goes on has a turn before it, which counts, and the next host
	/// has a paused one as it was.
	#[must_use]
	pub fn work(&self) -> HostSessions {
		return self.inner.storage.index.work(self.inner.starts.running());
	}

	/// The work that ends with the plugin `plugin`, when somebody turns it off (T-0246).
	/// A session whose agent starts counts, because a prompt can be on its way to it.
	#[must_use]
	pub(crate) fn work_of(&self, plugin: &str) -> HostSessions {
		let records = self.inner.records_of(plugin);
		let sessions: HashSet<_> = records.iter().map(|record| return record.identifier()).collect();
		let starting = records
			.iter()
			.filter(|record| return record.starting.try_lock().is_err())
			.count();

		return self
			.inner
			.storage
			.index
			.work_among(u64::try_from(starting).unwrap_or(u64::MAX), |session| {
				return sessions.contains(&session.identifier);
			});
	}

	/// Ends every agent of the plugin `plugin`, which somebody turned off, and returns once
	/// they ended. A turn that runs ends as one that the person stopped. What waits in a
	/// queue stays there, paused, and so do the reports that a session waits for, because no
	/// agent could take them.
	///
	/// The plugin is off already, so no agent of it starts after this.
	pub(crate) async fn end_plugin(&self, plugin: &str) {
		let records = self.inner.records_of(plugin);

		// Before the first turn ends, so that its report finds the pause.
		for record in &records {
			if !record.started().is_empty() {
				record.pause_for_reports(Stopper::Person);
			}
		}

		let mut runs = Vec::new();

		for record in &records {
			record.making.stop(Stop::Unwanted);

			// A start that is under way did not see that the plugin is off, and its agent runs once it is over.
			let starting = record.starting.lock().await;

			if let Some(run) = self.inner.run(record.identifier()) {
				let _ = run.send(Request::PluginOff);
				runs.push(run);
			}

			drop(starting);
		}

		for mut run in runs {
			run.wait().await;
		}
	}

	/// Closes the host to new work, unless a session has some. No turn starts
	/// between the look at the sessions and the closing: a prompt that comes
	/// before it makes this fail, and one that comes after it fails itself.
	///
	/// The caller then stops the host, because the sessions stay closed. Their
	/// agents run until [`shutdown`](Self::shutdown).
	///
	/// # Errors
	///
	/// Fails with the work of the sessions, which go on.
	pub fn close_when_idle(&self) -> Result<(), SessionsWorking> {
		return self
			.inner
			.starts
			.close(|starting| return self.inner.storage.index.work(starting));
	}

	/// Ends every agent, because the host stops (D-0042): a running turn ends
	/// with the stop reason that says so. Returns once the agents ended, or
	/// after the grace of the options and a margin.
	pub async fn shutdown(&self) {
		// The end of a turn would wake the session that asked for it, and nothing may start now.
		self.inner.starts.close_now();

		let runs: Vec<RunHandle> = self.inner.lock_runs().values().cloned().collect();

		let making: Vec<_> = self
			.inner
			.lock_records()
			.values()
			.filter(|record| return record.making.stop(Stop::HostStopping))
			.cloned()
			.collect();

		for run in &runs {
			let _ = run.send(Request::HostStopping);
		}

		let waiting = async {
			for mut run in runs {
				run.wait().await;
			}

			for record in making {
				drop(record.starting.lock().await);
			}
		};

		let _ = timeout(self.inner.options.stop_grace + SHUTDOWN_MARGIN, waiting).await;

		self.inner.storage.store.save_kept();
	}

	/// The secret of the agent that runs the session.
	#[cfg(test)]
	pub(crate) fn secret(&self, session: &SessionIdentifier) -> Option<SessionSecret> {
		return self.inner.run(session)?.secret;
	}

	/// Whether an agent runs the session.
	#[cfg(test)]
	pub(crate) fn has_agent(&self, session: &SessionIdentifier) -> bool {
		return self.inner.run(session).is_some();
	}

	/// Sends `request` to the agent of a session, which starts when none runs it.
	pub(super) async fn ask_agent<E>(
		&self,
		session: &SessionIdentifier,
		mut request: Request,
	) -> Result<(), RequestFailure<E>>
	where
		E: MethodError
			+ From<SessionNotFound>
			+ From<SessionNotOpen>
			+ From<ProjectFolderMissing>
			+ From<AgentNotReady>,
	{
		loop {
			let run = self.start_if_needed(session).await?;

			let Err(refused) = run.send(request) else {
				return Ok(());
			};

			// An agent that leaves takes nothing more, and the next one gets the request.
			if !run.is_leaving() {
				return Err(RequestFailure::rejected(not_open(session)));
			}

			request = refused;
		}
	}

	/// The agent that runs a session, which starts when none runs it. None starts for
	/// a session that cannot be read, because what it does could not be kept.
	async fn start_if_needed<E>(&self, session: &SessionIdentifier) -> Result<RunHandle, RequestFailure<E>>
	where
		E: MethodError
			+ From<SessionNotFound>
			+ From<SessionNotOpen>
			+ From<ProjectFolderMissing>
			+ From<AgentNotReady>,
	{
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		record.load()?;

		let guard = record.starting.lock().await;

		self.inner.check_on(&record).map_err(RequestFailure::rejected)?;

		if let Some(mut run) = self.inner.run(session) {
			if !run.is_leaving() {
				return Ok(run);
			}

			// Two agents must not write the history of one session.
			run.wait().await;
		}

		let details = record.details();
		let runtime = self.inner.runtime.wait().await;

		if !details.worktrees.is_empty() {
			// Nothing is made for an agent that cannot start.
			runtime.check_agent(&details.agent).await.map_err(RequestFailure::rejected)?;

			if !self.make_worktrees(&record).await {
				return Err(RequestFailure::rejected(not_open(session)));
			}
		}

		if let Some(project) = &details.project
			&& !record.folder().is_dir()
		{
			return Err(RequestFailure::rejected(missing_folder(project, record.folder())));
		}

		runtime.check_agent(&details.agent).await.map_err(RequestFailure::rejected)?;

		self.start(&record, details.agent_session).await;
		drop(guard);

		// A start that failed shows its error on the session.
		return self
			.inner
			.run(session)
			.ok_or_else(|| return RequestFailure::rejected(not_open(session)));
	}

	/// The agent that runs a session.
	fn running<E>(&self, session: &SessionIdentifier) -> Result<RunHandle, E>
	where
		E: From<SessionNotFound> + From<SessionNotOpen>,
	{
		self.inner.record(session)?;

		return self.inner.run(session).ok_or_else(|| return not_open(session).into());
	}

	/// Starts the agent of `record`, with the agent's own session to resume,
	/// and with what the person picked for a session that has no options yet. The
	/// caller holds the record's `starting` lock.
	pub(super) async fn start(&self, record: &Arc<SessionRecord>, agent_session: Option<AgentSessionIdentifier>) {
		let inner = &self.inner;
		let runtime = inner.runtime.wait().await;
		let session = record.identifier();
		let details = record.details();

		// Somebody can have turned the plugin off since the caller looked.
		let Some(plugin) = runtime.plugins.plugin(record.plugin()).filter(|plugin| return plugin.is_on()) else {
			return;
		};

		let plugin_failures = inner.plugin_failures(record.plugin());

		record.set_error(None);
		record.hold_agent();
		record.write_event("agent-starts", &[("resumes", yes_or_no(agent_session.is_some()))]);

		if details.project.is_none()
			&& let Err(error) = create_session_folder(record.folder())
		{
			let folder = record.folder().display();

			record.write_event("agent-not-started", &[("at", Detail::Word("folder"))]);
			record.set_error(Some(SessionError::new(format!(
				"the folder of the session, {folder}, could not be created: {error}"
			))));

			return;
		}

		let SessionPick { model, mode } = record.start_pick();

		let start = SessionStart {
			session: session.clone(),
			agent: details.agent.clone(),
			folder: record.folder().display().to_string(),
			agent_session,
			plan: record.plan(),
			model,
			mode,
		};

		let launch = match plugin.start_session(&start).await {
			Ok(launch) => launch,
			Err(error) => {
				let message = format!("the plugin {} failed: {error}", record.plugin());

				if error.discards_instance() {
					inner.end_plugin_sessions(record.plugin(), session, &message);
				}

				record.write_event("agent-not-started", &[("at", Detail::Word("plugin"))]);
				record.set_error(Some(SessionError::new(message)));

				return;
			}
		};

		let Some(agent_launch) = plugin.driver_launch(details.agent.as_str(), &launch.arguments, &launch.environment)
		else {
			return;
		};

		let has_tools = runtime
			.find_agent(&details.agent)
			.is_some_and(|(_, declaration)| return declaration.session_tools);

		let identity = runtime.access.clone().filter(|_| return has_tools).map(AgentIdentity::new);
		let secret = identity.as_ref().map(|identity| return identity.secret().clone());

		let process = match AgentProcess::spawn(&agent_launch, record.folder(), &runtime.environment, identity) {
			Ok(process) => process,
			Err(error) => {
				record.write_event("agent-not-started", &[("at", Detail::Word("process"))]);
				record.set_error(Some(SessionError::new(format!("the agent could not start: {error}"))));

				// The driver keeps the session since `start`, and forgets it now.
				let _ = plugin.on_exit(session, None).await;

				return;
			}
		};

		let (run, handle) = Run::new(
			Arc::clone(record),
			Arc::clone(&runtime.plugins),
			Arc::downgrade(inner),
			inner.options,
			process,
			secret,
			plugin_failures,
		);

		record.write_event("agent-started", &[]);
		inner.lock_runs().insert(session.clone(), handle);
		tokio::spawn(run.run(launch.actions));
	}
}

impl AgentRuntime {
	/// An agent that a loaded plugin declares and drives, with its plugin.
	fn find_agent(&self, agent: &AgentIdentifier) -> Option<(&Plugin, &AgentDeclaration)> {
		return self
			.plugins
			.agents()
			.find(|(_, declaration)| return declaration.identifier == agent.as_str())
			.filter(|(plugin, _)| return plugin.has_driver());
	}

	/// Checks that `agent` can start a session, and returns the identifier of its
	/// plugin.
	pub(super) async fn check_agent(&self, agent: &AgentIdentifier) -> Result<String, AgentNotReady> {
		let (plugin, declaration) = self
			.find_agent(agent)
			.ok_or_else(|| return not_ready(agent, AgentState::Missing, None))?;

		self.check_ready(plugin, declaration, agent).await?;

		return Ok(plugin.manifest().identifier.clone());
	}

	/// Checks that the plugin is on, that the agent's program is on the host's
	/// PATH (D-0043) and that its plugin supports the installed version (D-0080).
	async fn check_ready(
		&self,
		plugin: &Plugin,
		declaration: &AgentDeclaration,
		agent: &AgentIdentifier,
	) -> Result<(), AgentNotReady> {
		if !plugin.is_on() {
			return Err(not_ready(agent, AgentState::PluginOff, None));
		}

		let launch = plugin
			.launch(agent.as_str())
			.ok_or_else(|| return not_ready(agent, AgentState::Missing, None))?;

		if let Availability::Missing { .. } = launch.availability(&self.environment) {
			return Err(not_ready(agent, AgentState::Missing, declaration.install_hint.clone()));
		}

		return self.statuses.check_supported(agent).await;
	}
}

impl Inner {
	/// Ends the agent of every other session of `plugin` that started before
	/// the plugin lost its instance, since the plugin lost their state with it.
	/// `message` says what failed.
	pub(super) fn end_plugin_sessions(&self, plugin: &str, failed: &SessionIdentifier, message: &str) {
		let mut counts = lock(&self.plugin_failures);
		let count = counts.entry(plugin.to_owned()).or_default();
		*count += 1;
		let failures = *count;
		drop(counts);

		let error =
			SessionError::new(format!("{message}, in the session {failed}, and lost the state of this session"));

		for (session, run) in self.lock_runs().iter() {
			if session != failed && run.plugin == plugin && run.plugin_failures < failures && run.is_running() {
				let _ = run.send(Request::PluginFailed { error: error.clone() });
			}
		}
	}

	/// Whether somebody turned the plugin of the session of `record` off.
	pub(super) fn is_off(&self, record: &SessionRecord) -> bool {
		return self
			.runtime
			.get()
			.and_then(|runtime| return runtime.plugins.plugin(record.plugin()))
			.is_some_and(|plugin| return !plugin.is_on());
	}

	/// Checks that the plugin of the session of `record` is on, also while an agent of it
	/// still ends.
	fn check_on(&self, record: &SessionRecord) -> Result<(), AgentNotReady> {
		if self.is_off(record) {
			return Err(not_ready(&record.details().agent, AgentState::PluginOff, None));
		}

		return Ok(());
	}

	/// The sessions that the plugin `plugin` drives.
	fn records_of(&self, plugin: &str) -> Vec<Arc<SessionRecord>> {
		let records = self.lock_records();

		return records
			.values()
			.filter(|record| return record.plugin() == plugin)
			.cloned()
			.collect();
	}

	/// The models in the list of `agent`.
	pub(super) fn models(&self, agent: &AgentIdentifier) -> Vec<AgentModel> {
		return self
			.runtime
			.get()
			.map_or_default(|runtime| return runtime.statuses.models(agent));
	}

	/// An agent answered a session with a sign-in error: the list of agents
	/// shows that it needs one.
	pub(super) fn sign_in_required(&self, agent: &AgentIdentifier, hint: &str) {
		if let Some(runtime) = self.runtime.get() {
			runtime.statuses.sign_in_required(agent, hint);
		}
	}

	/// The folder of a project, where a new session of it runs.
	fn project_folder(&self, project: &ProjectIdentifier) -> Result<PathBuf, SessionCreateError> {
		let stored = self.storage.store.project(project).ok().flatten();
		let folder = stored
			.ok_or_else(|| return ProjectNotFound { project: project.clone() })?
			.folder;

		if !folder.is_dir() {
			return Err(missing_folder(project, &folder).into());
		}

		return Ok(folder);
	}

	/// Takes the records of the sessions of a project out of the host, so no
	/// request finds them.
	fn take_records_of(&self, project: &ProjectIdentifier) -> Vec<Arc<SessionRecord>> {
		let mut known = self.lock_records();

		let identifiers: Vec<SessionIdentifier> = known
			.iter()
			.filter(|(_, record)| return record.details().project.as_ref() == Some(project))
			.map(|(identifier, _)| return identifier.clone())
			.collect();

		let taken = identifiers
			.iter()
			.filter_map(|identifier| return known.remove(identifier))
			.collect();

		drop(known);

		return taken;
	}

	pub(super) fn record(&self, session: &SessionIdentifier) -> Result<Arc<SessionRecord>, SessionNotFound> {
		return self
			.lock_records()
			.get(session)
			.cloned()
			.ok_or_else(|| return SessionNotFound { session: session.clone() });
	}

	/// The agent that runs a session, when one still runs.
	pub(super) fn run(&self, session: &SessionIdentifier) -> Option<RunHandle> {
		return self.lock_runs().get(session).filter(|run| return run.is_running()).cloned();
	}

	/// The session whose agent runs with `secret`.
	pub(super) fn session_of(&self, secret: &SessionSecret) -> Option<SessionIdentifier> {
		return self
			.lock_runs()
			.iter()
			.find(|(_, run)| return run.is_running() && run.secret.as_ref() == Some(secret))
			.map(|(session, _)| return session.clone());
	}

	/// Adds the record that `create` makes, which also enters the index.
	fn add_record(
		&self,
		identifier: SessionIdentifier,
		parent: Option<&Arc<SessionRecord>>,
		create: impl FnOnce() -> Arc<SessionRecord>,
	) -> Arc<SessionRecord> {
		// Held over both, because a client that sees the session in the index asks for its topic at once.
		let mut records = self.lock_records();
		let record = create();

		if let Some(parent) = parent {
			parent.add_started(&record);
		}

		records.insert(identifier, Arc::clone(&record));
		drop(records);

		return record;
	}

	fn plugin_failures(&self, plugin: &str) -> u64 {
		return lock(&self.plugin_failures).get(plugin).copied().unwrap_or_default();
	}

	fn lock_records(&self) -> MutexGuard<'_, HashMap<SessionIdentifier, Arc<SessionRecord>>> {
		return lock(&self.records);
	}

	fn lock_runs(&self) -> MutexGuard<'_, HashMap<SessionIdentifier, RunHandle>> {
		return lock(&self.runs);
	}
}

/// The sessions that settle because they, or one above them, were to settle later.
fn settling(sessions: &[StoredSession]) -> HashSet<SessionIdentifier> {
	let known: HashMap<_, _> = sessions
		.iter()
		.map(|session| return (&session.details.identifier, &session.details))
		.collect();

	return sessions
		.iter()
		.filter(|session| {
			let mut line = successors(Some(&session.details), |details| {
				return details.parent.as_ref().and_then(|parent| return known.get(parent)).copied();
			});

			return line.any(|details| return details.settles_after_turn);
		})
		.map(|session| return session.details.identifier.clone())
		.collect();
}

/// Saves what a write could not, when nobody writes after it.
fn save_kept_writes(store: &Arc<SessionStore>) -> impl Future<Output = ()> + use<> {
	let kept = store.kept_writes();
	let store = Arc::downgrade(store);

	return async move {
		loop {
			kept.notified().await;
			sleep(SAVE_AGAIN).await;

			let Some(store) = store.upgrade() else {
				return;
			};

			// A database that is busy holds the write up for seconds. A write that fails again is kept again, and this hears
			// of it.
			let _ = spawn_blocking(move || return store.save_kept()).await;
		}
	};
}

/// Looks now and then for sessions that wait for nobody, as long as the host has its
/// sessions.
async fn look_for_silence(sessions: Weak<Inner>) {
	loop {
		let Some(interval) = sessions.upgrade().map(|inner| return inner.options.silence_look) else {
			return;
		};

		sleep(interval).await;

		let Some(inner) = sessions.upgrade() else {
			return;
		};

		let records: Vec<_> = inner.lock_records().values().cloned().collect();

		let sessions = Sessions { inner };

		// One that is paused waits for nobody, so its own parent can hear of what it did.
		for record in records {
			if record.look_for_silence() {
				sessions.tell_above(&record);
			}
		}
	}
}

/// Locks a map whose changes are single inserts, so a panic cannot leave it
/// half changed.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	return mutex.lock().unwrap_or_else(PoisonError::into_inner);
}

pub(super) fn not_open(session: &SessionIdentifier) -> SessionNotOpen {
	return SessionNotOpen { session: session.clone() };
}

fn not_ready(agent: &AgentIdentifier, state: AgentState, hint: Option<String>) -> AgentNotReady {
	return AgentNotReady { agent: agent.clone(), state, hint };
}

/// Checks that `models`, the list of `agent`, has the model of `choice`, and
/// that the model has its effort.
pub(super) fn check_offered(
	models: &[AgentModel],
	agent: &AgentIdentifier,
	choice: &ModelChoice,
) -> Result<(), ModelNotOffered> {
	let offered = models
		.iter()
		.find(|model| return model.value == choice.model)
		.is_some_and(|model| {
			return choice
				.effort
				.as_ref()
				.is_none_or(|effort| return model.efforts.iter().any(|offered| return offered.value == *effort));
		});

	if offered {
		return Ok(());
	}

	return Err(ModelNotOffered { agent: agent.clone(), model: choice.model.clone(), effort: choice.effort.clone() });
}

/// Creates the folder of a session without a project, which no other user can
/// open. A folder that exists stays as it is.
fn create_session_folder(folder: &Path) -> io::Result<()> {
	return DirBuilder::new().recursive(true).mode(DIRECTORY_MODE).create(folder);
}

fn missing_folder(project: &ProjectIdentifier, folder: &Path) -> ProjectFolderMissing {
	return ProjectFolderMissing { project: project.clone(), folder: folder.display().to_string() };
}
