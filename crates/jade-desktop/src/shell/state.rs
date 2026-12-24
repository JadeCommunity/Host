use jade_client::Listing;
use std::collections::BTreeMap;

use jade_client::AskKey;
use jade_client::SessionReading;
use jade_protocol::AgentIdentifier;
use jade_protocol::MessageIdentifier;
use jade_protocol::PluginSettings;
use jade_protocol::Project;
use jade_protocol::ProjectIdentifier;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::Timestamp;
use rune::TextEdit;

use super::Agent;
use super::AskForm;
use super::Composer;
use super::ConnectionState;
use super::DiffStates;
use super::FileDialogs;
use super::Intent;
use super::MainView;
use super::ModelPick;
use super::NewSessionPhase;
use super::OpenSession;
use super::Outbox;
use super::PreferenceFile;
use super::Preferences;
use super::Reply;
use super::SessionGroup;
use super::SettingsWindow;
use super::is_running;
use super::session_title;
use super::system_now;
use crate::components::PaneState;
use crate::theme::Appearance;

/// How much the clock of the rows may lag behind: they read the time since the last activity in whole minutes.
const CLOCK_STEP_MILLISECONDS: u64 = 30_000;

/// What the shell draws: the rows of the sidebar, the projects, the agents, the search and the state of the
/// connection.
///
/// The sessions, projects and agents mirror the lists of the host (D-0082), and refer to one another by identifier,
/// so a renamed project shows its new name on every row at once.
#[derive(Debug)]
pub struct ShellState {
	/// The name of the profile whose sessions the sidebar lists.
	pub profile: String,

	/// The sessions of the index, in the order of the host's list.
	pub sessions: Vec<Session>,

	pub projects: Vec<Project>,

	pub agents: Vec<Agent>,

	pub connection: ConnectionState,

	/// The groups that the person folded. Settled starts folded.
	pub folded: Vec<SessionGroup>,

	/// What the person typed in the search field of the sidebar. The sidebar lists the rows whose title or project
	/// holds it.
	pub search: TextEdit,

	/// The moment the rows measure the time since their last activity from.
	pub now: Timestamp,

	/// What the main area shows.
	pub main: MainView,

	/// Where the intents of the person go.
	pub outbox: Outbox,

	/// The composer of each session that the person wrote in, so a draft stays while another session shows.
	pub composers: BTreeMap<SessionIdentifier, Composer>,

	/// How the diffs of the open session show. They live here rather than in the open session, so that a diff view
	/// always finds a state to read.
	pub diffs: DiffStates,

	/// What the person did with each permission request and question of the open session. They live here rather than
	/// in the open session for the same reason as the diffs, and opening a session starts them again.
	pub asks: BTreeMap<AskKey, AskForm>,

	/// Who answers the file dialogs, such as the one that adds a folder as a project.
	pub file_dialogs: FileDialogs,

	/// The width of the sidebar and whether it shows.
	pub sidebar: PaneState,

	/// Where the width of the sidebar and whether it shows stay between launches.
	pub preferences: PreferenceFile,

	/// The settings of each plugin, as the host's list has them (D-0102).
	pub settings: Vec<PluginSettings>,

	/// The settings window, while it is open.
	pub settings_window: Option<SettingsWindow>,

	/// The model that the person used last, which a new session starts on (D-0101). The preference file keeps it.
	pub model_used_last: Option<ModelPick>,

	/// The mode and the themes that the person picked, which the view draws in (D-0108). The preference file keeps it.
	pub appearance: Appearance,
}

impl Default for ShellState {
	/// The first open: the Default profile with no project and no session, before the host answers.
	fn default() -> Self {
		return Self {
			profile: "Default".to_owned(),
			sessions: Vec::new(),
			projects: Vec::new(),
			agents: Vec::new(),
			connection: ConnectionState::Connecting,
			folded: vec![SessionGroup::Settled],
			search: TextEdit::default(),
			now: system_now(),
			main: MainView::Empty,
			outbox: Outbox::default(),
			composers: BTreeMap::new(),
			diffs: DiffStates::default(),
			asks: BTreeMap::new(),
			file_dialogs: FileDialogs::System,
			sidebar: Preferences::default().sidebar(),
			preferences: PreferenceFile::default(),
			settings: Vec::new(),
			settings_window: None,
			model_used_last: None,
			appearance: Appearance::default(),
		};
	}
}

impl ShellState {
	/// Whether the person searches for something.
	#[must_use]
	pub fn is_searching(&self) -> bool {
		return !self.search.text.trim().is_empty();
	}

	/// The sessions that show under `group` and match the search, in the order of the list.
	pub fn sessions_in(&self, group: SessionGroup) -> impl Iterator<Item = &Session> {
		let query = self.query();

		return self
			.sessions
			.iter()
			.filter(move |session| SessionGroup::of(session) == group && self.matches(session, &query));
	}

	#[must_use]
	pub fn is_folded(&self, group: SessionGroup) -> bool {
		return self.folded.contains(&group);
	}

	/// Folds the group when it is open and opens it when it is folded.
	pub fn toggle_fold(&mut self, group: SessionGroup) {
		let Some(index) = self.folded.iter().position(|folded| *folded == group) else {
			self.folded.push(group);

			return;
		};

		self.folded.remove(index);
	}

	/// The project with this identifier, or `None` before the list of projects holds it.
	#[must_use]
	pub fn project(&self, identifier: &ProjectIdentifier) -> Option<&Project> {
		return self.projects.iter().find(|project| project.identifier == *identifier);
	}

	/// The agent with this identifier, or `None` before the list of agents holds it.
	#[must_use]
	pub fn agent(&self, identifier: &AgentIdentifier) -> Option<&Agent> {
		return self.agents.iter().find(|agent| agent.identifier == *identifier);
	}

	/// The name of the project that `session` belongs to. It is empty for a session without a project (D-0143), and
	/// before the list of projects holds the project.
	#[must_use]
	pub fn project_name(&self, session: &Session) -> &str {
		return session
			.project
			.as_ref()
			.and_then(|project| self.project(project))
			.map_or("", |project| project.name.as_str());
	}

	pub fn show_connection(&mut self, connection: ConnectionState) {
		self.connection = connection;
	}

	/// Takes the sessions of the index, as the host's list has them now.
	pub fn show_sessions(&mut self, listing: Listing<Session>) {
		self.sessions = listing.entries;
	}

	/// Takes the projects, as the host's list has them now.
	pub fn show_projects(&mut self, listing: Listing<Project>) {
		self.projects = listing.entries;
	}

	/// Takes the agents, as the host's list has them now, and reads the mark of each.
	pub fn show_agents(&mut self, listing: Listing<jade_protocol::Agent>) {
		self.agents = listing.entries.into_iter().map(Agent::from).collect();
	}

	/// The session that the main area shows, if one is open.
	#[must_use]
	pub fn open_session(&self) -> Option<&OpenSession> {
		return match &self.main {
			MainView::Session(open) => Some(open),
			MainView::Empty | MainView::NewSession(_) => None,
		};
	}

	/// Shows the session in the main area, and asks the controller to follow it. The one way a session opens.
	pub fn open(&mut self, identifier: SessionIdentifier) {
		if self.open_session().is_some_and(|open| return open.identifier == identifier) {
			return;
		}

		self.main = MainView::Session(Box::new(OpenSession::new(identifier.clone())));
		self.diffs = DiffStates::default();
		self.asks.clear();
		self.outbox.send(Intent::Open(identifier));
	}

	/// Takes the state of the open session, as `jade-client` keeps it now. A reading of a session that is no longer
	/// open is dropped.
	pub fn show_reading(&mut self, identifier: &SessionIdentifier, reading: SessionReading) {
		let MainView::Session(open) = &mut self.main else {
			return;
		};

		if open.identifier != *identifier {
			return;
		}

		if let Some(state) = &reading.state {
			self.diffs.follow(&state.transcript);
		}

		open.reading = reading;
		self.track_questions();
	}

	/// Unfolds the tool calls and the thinking of the turn that answers `prompt`, or folds them again.
	pub fn toggle_turn(&mut self, prompt: Option<MessageIdentifier>) {
		let MainView::Session(open) = &mut self.main else {
			return;
		};

		if !open.unfolded.remove(&prompt) {
			open.unfolded.insert(prompt);
		}
	}

	/// Unfolds the plan of the open session, or folds it again.
	pub fn toggle_plan(&mut self) {
		if let MainView::Session(open) = &mut self.main {
			open.plan_unfolded = !open.plan_unfolded;
		}
	}

	/// Whether the open session runs a turn.
	#[must_use]
	pub fn is_turn_running(&self) -> bool {
		return self
			.open_session()
			.and_then(|open| return open.reading.state.as_ref())
			.is_some_and(|state| return is_running(&state.turn));
	}

	/// Applies how the host answered an intent.
	pub fn receive(&mut self, reply: Reply) {
		match reply {
			Reply::Opened { session, result } => {
				let MainView::Session(open) = &mut self.main else {
					return;
				};

				if open.identifier == session {
					open.notice = result.err().map(|refusal| return refusal.words);
				}
			}
			Reply::Created(Ok(session)) => self.created(session),
			Reply::ProjectAdded(Ok(project)) => self.project_added(project),
			Reply::Prompted { session, result } => self.prompted(&session, result),
			Reply::Cancelled { session, result: Err(refusal) } => self.not_cancelled(&session, refusal),
			Reply::OptionSet { session, result: Err(refusal) } => self.option_not_set(&session, refusal),
			Reply::Settled { session, result: Err(refusal) } => self.not_settled(&session, refusal),
			Reply::Deleted { session, result } => self.deleted(&session, result),
			Reply::Answered { session, ask, result } => self.answered(&session, ask, result),
			Reply::SettingSet { setting, result } => self.setting_set(&setting, result),
			Reply::Cancelled { result: Ok(()), .. }
			| Reply::OptionSet { result: Ok(()), .. }
			| Reply::Settled { result: Ok(()), .. } => {}
			Reply::Created(Err(refusal)) => self.not_created(refusal),
			Reply::ProjectAdded(Err(refusal)) => {
				if let MainView::NewSession(new) = &mut self.main {
					new.phase = NewSessionPhase::Failed(refusal);
				}
			}
		}
	}

	/// Writes the width of the sidebar, whether it shows, the model used last and the appearance to the preference file
	/// when they changed. While the person drags the edge of the sidebar it waits, so that a drag writes once, when it
	/// ends.
	pub fn keep_preferences(&mut self) {
		if self.sidebar.is_resizing() {
			return;
		}

		self.preferences
			.keep(&self.sidebar, self.model_used_last.as_ref(), &self.appearance);
	}

	/// Moves the clock of the window to `now`, and returns whether the view must draw again.
	///
	/// The clock moves every second while the open session runs a turn, whose time counts up, and otherwise only when
	/// the rows could read another time, so most ticks change nothing.
	pub fn tick(&mut self, now: Timestamp) -> bool {
		if !self.is_turn_running() && now.0.saturating_sub(self.now.0) < CLOCK_STEP_MILLISECONDS {
			return false;
		}

		self.now = now;

		return true;
	}

	/// The search in lower case, without the spaces around it.
	fn query(&self) -> String {
		return self.search.text.trim().to_lowercase();
	}

	/// Whether the title or the project of `session` holds `query`, which is in lower case. Every session matches an
	/// empty query.
	fn matches(&self, session: &Session, query: &str) -> bool {
		if query.is_empty() {
			return true;
		}

		return [session_title(session), self.project_name(session)]
			.into_iter()
			.any(|field| field.to_lowercase().contains(query));
	}
}
