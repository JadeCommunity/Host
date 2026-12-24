//! A host that serves the lists of a profile from memory, on a real socket, and a window without a screen that the
//! controller fills.

use std::collections::HashMap;
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use jade_client::Client;
use jade_client::ClientConfiguration;
use jade_host::socket::Caller;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::Topic;
use jade_host::socket::UnixSocketListener;
use jade_host::socket::add_method;
use jade_host::socket::add_method_with_caller;
use jade_host::state::StateDirectory;
use jade_protocol::Agent;
use jade_protocol::Answerer;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::Plan;
use jade_protocol::PluginSettings;
use jade_protocol::Project;
use jade_protocol::ProjectIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::QuestionUpdate;
use jade_protocol::SESSION_TOPIC_PREFIX;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::Setting;
use jade_protocol::SettingControl;
use jade_protocol::SettingSource;
use jade_protocol::SettingValue;
use jade_protocol::Timestamp;
use jade_protocol::Turn;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::Usage;
use jade_protocol::method::AgentList;
use jade_protocol::method::AgentListResult;
use jade_protocol::method::NoError;
use jade_protocol::method::PermissionAnswer;
use jade_protocol::method::PermissionAnswerError;
use jade_protocol::method::PermissionAnswerParameters;
use jade_protocol::method::ProjectAdd;
use jade_protocol::method::ProjectAddError;
use jade_protocol::method::ProjectList;
use jade_protocol::method::ProjectListResult;
use jade_protocol::method::QuestionAnswer;
use jade_protocol::method::QuestionAnswerError;
use jade_protocol::method::QuestionAnswerParameters;
use jade_protocol::method::SessionCreate;
use jade_protocol::method::SessionCreateError;
use jade_protocol::method::SessionCreateParameters;
use jade_protocol::method::SessionList;
use jade_protocol::method::SessionListResult;
use jade_protocol::method::SessionOpen;
use jade_protocol::method::SessionOpenError;
use jade_protocol::method::SessionPrompt;
use jade_protocol::method::SessionPromptError;
use jade_protocol::method::SessionPromptResult;
use jade_protocol::method::SessionSetConfigurationOption;
use jade_protocol::method::SessionSetConfigurationOptionError;
use jade_protocol::method::SettingList;
use jade_protocol::method::SettingListResult;
use jade_protocol::method::SettingSet;
use jade_protocol::method::SettingSetError;
use jade_protocol::method::SettingSetParameters;
use jade_protocol::method::reason::ConfigurationOptionNotFound;
use jade_protocol::method::reason::FolderNotFound;
use jade_protocol::method::reason::ModelNotOffered;
use jade_protocol::method::reason::PermissionOptionNotFound;
use jade_protocol::method::reason::PermissionRequestNotFound;
use jade_protocol::method::reason::PluginNotFound;
use jade_protocol::method::reason::QuestionNotFound;
use jade_protocol::method::reason::SessionNotFound;
use jade_protocol::method::reason::SettingNotFound;
use jade_protocol::method::reason::SettingSetInFile;
use jade_protocol::method::reason::SettingValueInvalid;
use rune::Env;
use rune::Runtime;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio::time::sleep;

use crate::controller::control;
use crate::host::CLIENT_NAME;
use crate::host::tests::support::PATIENCE;
use crate::host::tests::support::TestResult;
use crate::host::tests::support::configuration;
use crate::shell::Answer;
use crate::shell::ConnectionState;
use crate::shell::Outbox;
use crate::shell::ShellState;
use crate::shell::application;

const SIZE: (f32, f32) = (1120.0, 760.0);

/// The lists that the client recorded from a host (T-0041).
pub const RECORDED_SESSIONS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/session-list.json");
pub const RECORDED_AGENTS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/agent-list.json");
pub const RECORDED_PROJECTS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/project-list.json");
pub const RECORDED_WORKING: &str =
	include_str!("../../../../jade-client/src/lists/tests/fixtures/index-session-working.json");
pub const RECORDED_INSTALLED: &str =
	include_str!("../../../../jade-client/src/lists/tests/fixtures/agents-agent-installed.json");
pub const RECORDED_SETTINGS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/setting-list.json");

/// The state of a real session of Pi that offers models and thinking levels, whose options a created session takes.
const RECORDED_CONFIGURATION: &str =
	include_str!("../../../../jade-client/src/session/tests/recordings/pi-configuration.expected.json");

/// The identifier that the host gives the session it creates.
pub const CREATED: &str = "session-created";

/// How long after a client subscribes to a session the host keeps sending its snapshot.
///
/// A topic of the socket's router has no snapshots of its own, so a client that subscribes without a sequence number
/// gets only the updates after it. The host sends the whole state again a few times instead, which changes nothing
/// once the client has it.
const SNAPSHOT_REPEATS: usize = 20;
const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(10);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	return mutex.lock().unwrap_or_else(PoisonError::into_inner);
}

/// What the host holds: the lists, and the topics whose updates keep a client's lists current.
#[derive(Default)]
struct Held {
	index: Topic,
	agents_topic: Topic,
	projects_topic: Topic,
	sessions: Mutex<Vec<Session>>,
	agents: Mutex<Vec<Agent>>,
	projects: Mutex<Vec<Project>>,

	/// The topic and the state of each session that the host created.
	states: Mutex<HashMap<SessionIdentifier, (Topic, SessionSnapshot)>>,

	/// The answers that reached the host, in order.
	answers: Mutex<Vec<Answered>>,

	settings_topic: Topic,

	/// The settings of each plugin, which `setting/set` changes as the host does for the profile.
	settings: Mutex<Vec<PluginSettings>>,

	/// The values that `setting/set` took, in order.
	settings_set: Mutex<Vec<SettingSetParameters>>,

	/// The parameters of each `session/create` that reached the host, in order.
	creates: Mutex<Vec<SessionCreateParameters>>,

	/// Whether the topics of the sessions hold back the snapshots they send after a subscription.
	snapshots_on_hold: AtomicBool,
}

/// An answer that reached the host, with the name of the client that gave it (D-0097).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
	pub session: SessionIdentifier,
	pub answer: Answer,
	pub by: Option<String>,
}

/// A host that serves from memory. Clones share what it holds.
#[derive(Clone, Default)]
pub struct Host {
	held: Arc<Held>,
}

impl Host {
	/// A host with the lists that the client recorded.
	pub fn recorded() -> Result<Self, Box<dyn Error>> {
		let host = Self::default();
		let sessions: SessionListResult = serde_json::from_str(RECORDED_SESSIONS)?;
		let agents: AgentListResult = serde_json::from_str(RECORDED_AGENTS)?;
		let projects: ProjectListResult = serde_json::from_str(RECORDED_PROJECTS)?;

		*lock(&host.held.sessions) = sessions.sessions;
		*lock(&host.held.agents) = agents.agents;
		*lock(&host.held.projects) = projects.projects;

		let settings: SettingListResult = serde_json::from_str(RECORDED_SETTINGS)?;

		*lock(&host.held.settings) = settings.plugins;

		return Ok(host);
	}

	/// Starts serving on the socket of the state directory. Each call is a new run of the host, as after a restart.
	///
	/// A prompt reaches the run, which counts it and never answers, as a host that stops before it does.
	pub fn serve(&self, state_directory: &Path) -> Result<Serving, Box<dyn Error>> {
		let state = StateDirectory::open(state_directory)?;
		let listener = UnixSocketListener::bind_in(&state)?;
		let prompts = Prompts::default();

		let router = add_method::<SessionPrompt, _, _, _, _>(self.router(), &prompts, |prompts, _| async move {
			prompts.0.fetch_add(1, Ordering::SeqCst);

			return std::future::pending::<Result<SessionPromptResult, SessionPromptError>>().await;
		});

		let server = Server::new(router);

		let task = tokio::spawn(async move {
			let _ = server.serve(listener).await;
		});

		return Ok(Serving { task, prompts });
	}

	/// Gives an agent of the list its new state, and tells the clients.
	pub fn upsert_agent(&self, agent: Agent) -> TestResult {
		let mut agents = lock(&self.held.agents);

		match agents.iter_mut().find(|held| return held.identifier == agent.identifier) {
			Some(held) => *held = agent.clone(),
			None => agents.push(agent.clone()),
		}

		self.held.agents_topic.publish(serde_json::to_value(Update::Agent(agent))?);
		drop(agents);

		return Ok(());
	}

	/// Changes the state of a session that the host created, and sends the whole of it to the clients.
	pub fn change_session(&self, session: &str, change: impl FnOnce(&mut SessionSnapshot)) -> TestResult {
		let mut states = lock(&self.held.states);
		let (topic, state) = states
			.get_mut(&SessionIdentifier::new(session))
			.ok_or("the host has no such session")?;

		change(state);
		topic.publish(serde_json::to_value(Update::SessionSnapshot(Box::new(state.clone())))?);
		drop(states);

		return Ok(());
	}

	/// Adds a session with its state, as when it started before the window opened: it enters the index, and its topic
	/// sends the state.
	pub fn add_session(&self, state: SessionSnapshot) -> TestResult {
		let details = state.details.clone();

		lock(&self.held.states).insert(details.identifier.clone(), (Topic::new(), state));

		return self.upsert_session(details);
	}

	/// Holds back the snapshots of the sessions, as a host that is slow to send them, so that a client stays without the
	/// state of a session it follows.
	pub fn hold_snapshots(&self) {
		self.held.snapshots_on_hold.store(true, Ordering::SeqCst);
	}

	/// Sends the snapshots that [`Host::hold_snapshots`] held back.
	pub fn release_snapshots(&self) {
		self.held.snapshots_on_hold.store(false, Ordering::SeqCst);
	}

	/// The answers that reached the host, in order.
	pub fn answers(&self) -> Vec<Answered> {
		return lock(&self.held.answers).clone();
	}

	/// The parameters of each `session/create` that reached the host, in order.
	pub fn creates(&self) -> Vec<SessionCreateParameters> {
		return lock(&self.held.creates).clone();
	}

	/// Drops the models of an agent of the list without telling the clients, as when a listing of the host changed
	/// them and its update has not reached the window yet.
	pub fn forget_models(&self, agent: &str) {
		for held in lock(&self.held.agents)
			.iter_mut()
			.filter(|held| return held.identifier.as_str() == agent)
		{
			held.models.clear();
		}
	}

	/// Adds a session to the index, or replaces the one with its identifier, and tells the clients.
	pub fn upsert_session(&self, session: Session) -> TestResult {
		let mut sessions = lock(&self.held.sessions);

		match sessions.iter_mut().find(|held| return held.identifier == session.identifier) {
			Some(held) => *held = session.clone(),
			None => sessions.push(session.clone()),
		}

		// Under the lock, so that a list asked for in between holds the sequence number it reflects.
		self.held.index.publish(serde_json::to_value(Update::IndexSession(session))?);
		drop(sessions);

		return Ok(());
	}

	/// Starts a session: it enters the index, and its topic sends its state.
	fn create(
		&self,
		project: Option<ProjectIdentifier>,
		agent: jade_protocol::AgentIdentifier,
	) -> Result<Session, Box<dyn Error>> {
		let session = Session {
			identifier: SessionIdentifier::new(CREATED),
			agent,
			agent_session: None,
			project,
			title: None,
			state: SessionState::Active,
			waiting_for_person: false,
			settles_after_turn: false,
			error: None,
			created_at: Timestamp(1_797_552_000_000),
			updated_at: Timestamp(1_797_552_000_000),
			lines_added: 0,
			lines_removed: 0,
		};

		let recorded: SessionSnapshot = serde_json::from_str(RECORDED_CONFIGURATION)?;

		let state = SessionSnapshot {
			details: session.clone(),
			transcript: Vec::new(),
			plan: Plan::default(),
			configuration_options: recorded.configuration_options,
			slash_commands: Vec::new(),
			usage: Usage::default(),
			turn: Turn::default(),
			turn_times: Vec::new(),
			permission_requests: Vec::new(),
			questions: Vec::new(),
		};

		lock(&self.held.states).insert(session.identifier.clone(), (Topic::new(), state));
		self.upsert_session(session.clone())?;

		return Ok(session);
	}

	/// Refuses a model that the agent's list lacks, or an effort that the model lacks, as the host does (T-0078).
	fn check_model(&self, parameters: &SessionCreateParameters) -> Result<(), SessionCreateError> {
		let Some(choice) = &parameters.model else {
			return Ok(());
		};

		let offered = lock(&self.held.agents)
			.iter()
			.filter(|agent| return agent.identifier == parameters.agent)
			.flat_map(|agent| return agent.models.iter())
			.any(|model| {
				return model.value == choice.model
					&& choice.effort.as_ref().is_none_or(|effort| {
						return model.efforts.iter().any(|offered| return offered.value == *effort);
					});
			});

		if offered {
			return Ok(());
		}

		return Err(SessionCreateError::ModelNotOffered(ModelNotOffered {
			agent: parameters.agent.clone(),
			model: choice.model.clone(),
			effort: choice.effort.clone(),
		}));
	}

	/// The topic of a session, which sends the session's state a few times after each subscription.
	fn session_topic(&self, session: &str) -> Option<Topic> {
		let identifier = SessionIdentifier::new(session);
		let topic = lock(&self.held.states)
			.get(&identifier)
			.map(|(topic, _)| return topic.clone())?;

		let host = self.clone();

		tokio::spawn(async move {
			let mut sent = 0;

			while sent < SNAPSHOT_REPEATS {
				sleep(SNAPSHOT_INTERVAL).await;

				if host.held.snapshots_on_hold.load(Ordering::SeqCst) {
					continue;
				}

				let _ = host.change_session(identifier.as_str(), |_| {});
				sent += 1;
			}
		});

		return Some(topic);
	}

	/// Answers a permission request that waits, as the host does: the first answer wins and is stamped with the name of
	/// the client (D-0097).
	fn answer_permission(
		&self,
		parameters: PermissionAnswerParameters,
		caller: &Caller,
	) -> Result<(), PermissionAnswerError> {
		let PermissionAnswerParameters { session, request, option } = parameters;
		let by = caller.name().map(str::to_owned);
		let not_found = || {
			return PermissionAnswerError::PermissionRequestNotFound(PermissionRequestNotFound {
				session: session.clone(),
				request: request.clone(),
			});
		};

		self.close_ask(&session, not_found, |state| {
			let position = state
				.permission_requests
				.iter()
				.position(|held| return held.identifier == request)
				.ok_or_else(not_found)?;

			if !state.permission_requests[position]
				.options
				.iter()
				.any(|held| return held.identifier == option)
			{
				return Err(PermissionAnswerError::PermissionOptionNotFound(PermissionOptionNotFound {
					session: session.clone(),
					request: request.clone(),
					option: option.clone(),
				}));
			}

			let answered = state.permission_requests.remove(position);

			return Ok(Update::SessionPermissionRequest(PermissionRequestUpdate {
				session: session.clone(),
				request: answered.identifier,
				tool_call: answered.tool_call,
				title: answered.title,
				options: answered.options,
				status: PermissionRequestStatus::Answered,
				selected_option: Some(option.clone()),
				answered_by: Some(Answerer { name: by.clone() }),
			}));
		})?;

		lock(&self.held.answers).push(Answered { session, answer: Answer::Permission { request, option }, by });

		return Ok(());
	}

	/// Answers a question that waits, as [`Host::answer_permission`] does a permission request.
	fn answer_question(
		&self,
		parameters: QuestionAnswerParameters,
		caller: &Caller,
	) -> Result<(), QuestionAnswerError> {
		let QuestionAnswerParameters { session, question, answer } = parameters;
		let by = caller.name().map(str::to_owned);
		let not_found = || {
			return QuestionAnswerError::QuestionNotFound(QuestionNotFound {
				session: session.clone(),
				question: question.clone(),
			});
		};

		self.close_ask(&session, not_found, |state| {
			let position = state
				.questions
				.iter()
				.position(|held| return held.identifier == question)
				.ok_or_else(not_found)?;

			let answered = state.questions.remove(position);

			return Ok(Update::SessionQuestion(QuestionUpdate {
				session: session.clone(),
				question: answered.identifier,
				title: answered.title,
				detail: answered.detail,
				input: answered.input,
				status: QuestionStatus::Answered,
				answer: Some(answer.clone()),
				answered_by: Some(Answerer { name: by.clone() }),
			}));
		})?;

		lock(&self.held.answers).push(Answered { session, answer: Answer::Question { question, answer }, by });

		return Ok(());
	}

	/// Takes an ask of `session` out of its state with `take`, which returns the update that closes it, as the host
	/// does: the clients get that update, then the state without the ask, and the index stops marking the session once
	/// nothing else waits. `failed` is the error when the session is gone or an update cannot be written.
	fn close_ask<E>(
		&self,
		session: &SessionIdentifier,
		failed: impl Fn() -> E,
		take: impl FnOnce(&mut SessionSnapshot) -> Result<Update, E>,
	) -> Result<(), E> {
		let mut states = lock(&self.held.states);
		let (topic, state) = states.get_mut(session).ok_or_else(&failed)?;
		let update = take(state)?;

		stop_waiting(state);

		for update in [update, Update::SessionSnapshot(Box::new(state.clone()))] {
			topic.publish(serde_json::to_value(update).map_err(|_| return failed())?);
		}

		let details = state.details.clone();

		drop(states);

		return self.upsert_session(details).map_err(|_| return failed());
	}

	fn router(&self) -> Router {
		let topics = self.clone();

		let router = Router::new()
			.topic("index", self.held.index.clone())
			.topic("agents", self.held.agents_topic.clone())
			.topic("projects", self.held.projects_topic.clone())
			.topic_family(SESSION_TOPIC_PREFIX, move |session| return topics.session_topic(session));

		let router = add_method::<SessionCreate, _, _, _, _>(router, self, |host, parameters| async move {
			lock(&host.held.creates).push(parameters.clone());
			host.check_model(&parameters)?;

			return host.create(parameters.project, parameters.agent).map_err(|error| {
				return SessionCreateError::ProjectNotFound(jade_protocol::method::reason::ProjectNotFound {
					project: ProjectIdentifier::new(error.to_string()),
				});
			});
		});

		let router =
			add_method::<SessionSetConfigurationOption, _, _, _, _>(router, self, |host, parameters| async move {
				let not_found = || {
					return SessionSetConfigurationOptionError::ConfigurationOptionNotFound(
						ConfigurationOptionNotFound {
							session: parameters.session.clone(),
							option: parameters.option.clone(),
						},
					);
				};

				let ConfigurationOptionValue::Select(value) = &parameters.value else {
					return Err(not_found());
				};

				let changed = host.change_session(parameters.session.as_str(), |state| {
					for option in &mut state.configuration_options {
						if let ConfigurationOptionControl::Select(select) = &mut option.control
							&& option.identifier == parameters.option
						{
							select.current_value.clone_from(&value.value);
						}
					}
				});

				return changed.map_err(|_| return not_found());
			});

		let router = add_method_with_caller::<PermissionAnswer, _, _, _, _>(
			router,
			self,
			|host, parameters, caller: Caller| async move { return host.answer_permission(parameters, &caller) },
		);

		let router = add_method_with_caller::<QuestionAnswer, _, _, _, _>(
			router,
			self,
			|host, parameters, caller: Caller| async move { return host.answer_question(parameters, &caller) },
		);

		let router = add_method::<SessionOpen, _, _, _, _>(router, self, |host, parameters| async move {
			let found = lock(&host.held.sessions)
				.iter()
				.find(|session| return session.identifier == parameters.session)
				.cloned();

			return found.ok_or(SessionOpenError::SessionNotFound(SessionNotFound { session: parameters.session }));
		});

		let router = add_method::<ProjectAdd, _, _, _, _>(router, self, |host, parameters| async move {
			let Some(name) = parameters
				.folder
				.strip_prefix('/')
				.and_then(|path| return path.rsplit('/').next())
			else {
				return Err(ProjectAddError::FolderNotFound(FolderNotFound { folder: parameters.folder }));
			};

			let project = Project {
				identifier: ProjectIdentifier::new(name),
				name: name.to_owned(),
				folder: parameters.folder.clone(),
				folder_exists: true,
			};

			let mut projects = lock(&host.held.projects);

			projects.push(project.clone());
			host.held
				.projects_topic
				.publish(serde_json::to_value(Update::Project(project.clone())).unwrap_or_default());

			drop(projects);

			return Ok(project);
		});

		let router = add_method::<SessionList, _, _, _, _>(router, self, |host, _| async move {
			let sessions = lock(&host.held.sessions);

			return Ok::<_, NoError>(SessionListResult {
				sessions: sessions.clone(),
				sequence: host.held.index.latest_sequence(),
			});
		});

		let router = add_method::<AgentList, _, _, _, _>(router, self, |host, _| async move {
			let agents = lock(&host.held.agents);

			return Ok::<_, NoError>(AgentListResult {
				agents: agents.clone(),
				sequence: host.held.agents_topic.latest_sequence(),
			});
		});

		let router = add_method::<ProjectList, _, _, _, _>(router, self, |host, _| async move {
			let projects = lock(&host.held.projects);

			return Ok::<_, NoError>(ProjectListResult {
				projects: projects.clone(),
				sequence: host.held.projects_topic.latest_sequence(),
			});
		});

		return self.settings_router(router);
	}
}

/// Once nothing waits for the person, the turn goes on and the session stops waiting.
fn stop_waiting(state: &mut SessionSnapshot) {
	if !state.permission_requests.is_empty() || !state.questions.is_empty() {
		return;
	}

	state.details.waiting_for_person = false;

	if state.turn.state == TurnState::WaitingForAnswer {
		state.turn.state = TurnState::Running;
	}
}

/// How many prompts reached a run of the host.
#[derive(Clone, Debug, Default)]
pub struct Prompts(Arc<AtomicUsize>);

/// A run of the host. Dropping it, or [`Serving::stop`], ends the run as a crash does.
pub struct Serving {
	task: JoinHandle<()>,
	prompts: Prompts,
}

impl Serving {
	/// How many prompts reached this run.
	pub fn prompts(&self) -> usize {
		return self.prompts.0.load(Ordering::SeqCst);
	}

	/// Ends the run, and waits until its socket is gone.
	pub async fn stop(mut self) {
		self.task.abort();

		let _ = (&mut self.task).await;
	}
}

impl Drop for Serving {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// The first open of a window that reaches its host. The connection is not the controller's: `HostConnection` fills it.
pub fn connected() -> ShellState {
	return ShellState { connection: ConnectionState::Connected, ..ShellState::default() };
}

/// The window without a screen, with a controller that fills it from a host.
pub struct Window {
	pub runtime: Runtime<ShellState>,
	controller: JoinHandle<()>,
	seconds: f64,
}

impl Window {
	/// Opens the window on `state`, and starts a controller on the host of the state directory.
	pub fn open(state: ShellState, state_directory: &Path) -> Self {
		let (outbox, intents) = Outbox::channel();
		let application = application().with_state(ShellState { outbox, ..state });
		let shell = application.handle();
		let mut runtime = application.headless_runtime(SIZE, Env::new(true, 1.0));
		let client =
			Client::start(ClientConfiguration { name: Some(CLIENT_NAME.to_owned()), ..configuration(state_directory) });

		let controller = tokio::spawn(control(client, intents, shell));

		runtime.frame(0.0);

		return Self { runtime, controller, seconds: 0.0 };
	}

	/// Draws frames until `done` holds, and fails after [`PATIENCE`] with `what` in the message.
	// A window is not `Send`, as a real one stays on its thread. The tests run on a current-thread runtime, so the
	// future never leaves the test's thread.
	#[allow(clippy::future_not_send)]
	pub async fn until(&mut self, what: &str, done: impl Fn(&Runtime<ShellState>) -> bool) -> TestResult {
		let deadline = Instant::now() + PATIENCE;

		while !done(&self.runtime) {
			if Instant::now() > deadline {
				return Err(format!("the window never showed {what}").into());
			}

			sleep(Duration::from_millis(10)).await;

			self.seconds += 0.01;
			self.runtime.frame(self.seconds);
		}

		return Ok(());
	}
}

impl Window {
	/// Clicks the element keyed `key` and types `words` into it.
	pub fn type_in(&mut self, key: &str, words: &str) {
		self.runtime.click(key);
		self.runtime
			.key(rune::KeyEvent { key: rune::Key::Text(words.to_owned()), mods: rune::Mods::default() });

		self.runtime.frame(self.seconds);
	}

	/// Presses Return.
	pub fn press_return(&mut self) {
		self.runtime
			.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });

		self.runtime.frame(self.seconds);
	}

	/// Presses Escape.
	pub fn press_escape(&mut self) {
		self.runtime
			.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });

		self.runtime.frame(self.seconds);
	}

	/// Presses the element keyed `key`, as a click does, and draws the next frame.
	pub fn press(&mut self, key: &str) {
		self.runtime.click(key);
		self.runtime.frame(self.seconds);
	}
}

impl Drop for Window {
	fn drop(&mut self) {
		self.controller.abort();
	}
}

/// What `setting/set` changes, as the host does: the value kept for the profile, or the default back.
fn apply_setting(setting: &mut Setting, value: Option<SettingValue>) -> Result<(), String> {
	let Some(value) = value else {
		setting.source = SettingSource::Default;

		if let SettingControl::Text(text) = &mut setting.control {
			text.value.clone_from(&text.default);
		}

		return Ok(());
	};

	match (&mut setting.control, value) {
		(SettingControl::Text(_), SettingValue::Text(text)) if text.value.is_empty() => {
			return Err("the program cannot be empty".to_owned());
		}
		(SettingControl::Text(control), SettingValue::Text(text)) => control.value = text.value,
		(SettingControl::Arguments(control), SettingValue::Arguments(arguments)) => control.value = arguments.value,
		(SettingControl::Variables(control), SettingValue::Variables(variables)) => control.value = variables.value,
		_ => return Err("the value has another type than the setting".to_owned()),
	}

	setting.source = SettingSource::Profile;

	return Ok(());
}

impl Host {
	/// Marks a setting as set in the configuration file, which wins over the profile.
	pub fn set_in_file(&self, plugin: &str, key: &str) {
		let mut settings = lock(&self.held.settings);
		let setting = settings
			.iter_mut()
			.filter(|settings| return settings.plugin.as_str() == plugin)
			.flat_map(|settings| return &mut settings.settings)
			.find(|setting| return setting.key == key);

		if let Some(setting) = setting {
			setting.source = SettingSource::File;
		}

		drop(settings);
	}

	/// The values that `setting/set` took, in order.
	pub fn settings_set(&self) -> Vec<SettingSetParameters> {
		return lock(&self.held.settings_set).clone();
	}

	fn set_setting(&self, parameters: SettingSetParameters) -> Result<PluginSettings, SettingSetError> {
		let SettingSetParameters { plugin, key, value } = parameters.clone();
		let mut settings = lock(&self.held.settings);

		let Some(plugin_settings) = settings.iter_mut().find(|settings| return settings.plugin == plugin) else {
			return Err(SettingSetError::PluginNotFound(PluginNotFound { plugin }));
		};

		let Some(setting) = plugin_settings.settings.iter_mut().find(|setting| return setting.key == key) else {
			return Err(SettingSetError::SettingNotFound(SettingNotFound { plugin, key }));
		};

		if setting.source == SettingSource::File {
			return Err(SettingSetError::SettingSetInFile(SettingSetInFile { plugin, key }));
		}

		apply_setting(setting, value).map_err(|problem| {
			return SettingSetError::SettingValueInvalid(SettingValueInvalid { plugin, key, problem });
		})?;

		let changed = plugin_settings.clone();

		lock(&self.held.settings_set).push(parameters);

		// Under the lock, so that a list asked for in between holds the sequence number it reflects.
		self.held
			.settings_topic
			.publish(serde_json::to_value(Update::SettingsPlugin(changed.clone())).unwrap_or_default());

		drop(settings);

		return Ok(changed);
	}

	fn settings_router(&self, router: Router) -> Router {
		let router = router.topic("settings", self.held.settings_topic.clone());

		let router = add_method::<SettingSet, _, _, _, _>(router, self, |host, parameters| async move {
			return host.set_setting(parameters);
		});

		return add_method::<SettingList, _, _, _, _>(router, self, |host, _| async move {
			let settings = lock(&host.held.settings);

			return Ok::<_, NoError>(SettingListResult {
				plugins: settings.clone(),
				sequence: host.held.settings_topic.latest_sequence(),
			});
		});
	}
}

impl Window {
	/// Clicks into the editor of the field keyed `key`, whose box and editor are both text boxes, and puts the caret at
	/// the end of its text.
	pub fn click_into(&mut self, key: &str) {
		let path = key.replace('/', "%2F");
		let editor = self
			.runtime
			.elements()
			.into_iter()
			.rev()
			.find(|element| return element.path.contains(&path) && element.role == "textbox")
			.unwrap_or_else(|| panic!("{key} has no editor"));

		let [left, top, width, height] = editor.rect;

		self.runtime.pointer_down(left + width / 2.0, top + height / 2.0);
		self.runtime.pointer_up(left + width / 2.0, top + height / 2.0);
		self.runtime.frame(self.seconds);
		self.press_key(rune::Key::End, rune::Mods { cmd: true, ..rune::Mods::default() });
	}

	/// Presses `key` with `mods` held.
	pub fn press_key(&mut self, key: rune::Key, mods: rune::Mods) {
		self.runtime.key(rune::KeyEvent { key, mods });
		self.runtime.frame(self.seconds);
	}
}
