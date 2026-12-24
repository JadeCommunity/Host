//! Shell states that stand in for the lists of the host in the stories and the tests (D-0082), and one for each state
//! of the connection.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use jade_client::Ask;
use jade_client::ListStatus;
use jade_client::Listing;
use jade_client::SessionReading;
use jade_client::SessionStatus;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentModel;
use jade_protocol::AgentState;
use jade_protocol::Answerer;
use jade_protocol::ArgumentsSettingControl;
use jade_protocol::BooleanSettingControl;
use jade_protocol::IntegerSettingControl;
use jade_protocol::NumberSettingControl;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PluginIdentifier;
use jade_protocol::PluginSettings;
use jade_protocol::Project;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProtocolVersion;
use jade_protocol::Question;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::Setting;
use jade_protocol::SettingChoice;
use jade_protocol::SettingControl;
use jade_protocol::SettingSource;
use jade_protocol::SlashCommand;
use jade_protocol::TextSettingControl;
use jade_protocol::Timestamp;
use jade_protocol::ToolCallStatus;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::VariablesSettingControl;
use jade_protocol::VersionRange;
use rune::OwnedIcon;
use rune::TextEdit;

use super::Agent;
use super::Composer;
use super::ConnectionState;
use super::Delivery;
use super::LOCAL_HOST;
use super::MainView;
use super::ModelPick;
use super::NewSession;
use super::NewSessionList;
use super::Refusal;
use super::SettingsPage;
use super::SettingsWindow;
use super::ShellState;

/// The project of the fixtures.
pub const PROJECT: &str = "monodrive";

/// The host of the fixtures.
pub const HOST: &str = LOCAL_HOST;

/// The agent of the fixtures.
pub const AGENT: &str = "Claude Code";

/// The identifier of the session of [`idle_session`].
pub const IDLE_IDENTIFIER: &str = "idle";

/// The moment the fixtures measure the time since the last activity from: 2026-12-17 at 12:00 UTC.
pub const NOW: Timestamp = Timestamp(1_797_508_800_000);

const MINUTE: u64 = 60_000;

/// What the search of [`searching`] holds.
pub const SEARCH: &str = "effect";

/// The listing of the models of Claude Code 2.1.339 (T-0078), whose last line holds the models that its plugin reads.
const CLAUDE_CODE_MODELS: &str = include_str!("../../../jade-plugin-claude-code/recordings/models.jsonl");

/// The listing of the models of Pi 1.8.0 (T-0078), whose last line holds the models that its plugin reads.
const PI_MODELS: &str = include_str!("../../../jade-plugin-pi/recordings/models.jsonl");

/// The models at the JSON pointer `pointer` of the last line of a recorded listing that has it.
///
/// # Panics
///
/// When no line has the pointer, or it holds no list of models, which the tests of the plugin would catch first.
fn recorded_models(recording: &str, pointer: &str) -> Vec<AgentModel> {
	let models = recording
		.lines()
		.filter_map(|line| return serde_json::from_str::<serde_json::Value>(line).ok()?.pointer(pointer).cloned())
		.next_back()
		.expect("a recorded listing holds the models that the plugin reads");

	return serde_json::from_value(models).expect("the recorded models are models of the protocol");
}

/// The mark that a plugin's `icon.svg` draws.
fn plugin_mark(cell: &'static OnceLock<OwnedIcon>, name: &str, document: &str) -> OwnedIcon {
	return cell
		.get_or_init(|| {
			return OwnedIcon::from_restricted_svg(name, document).expect("the icon of a plugin is a restricted SVG");
		})
		.clone();
}

/// Claude Code, installed, with the mark of its plugin and the models that it listed.
#[must_use]
pub fn claude_code() -> Agent {
	static MARK: OnceLock<OwnedIcon> = OnceLock::new();

	let mark = plugin_mark(&MARK, "claude-code", include_str!("../../../jade-plugin-claude-code/icon.svg"));

	return Agent {
		identifier: AgentIdentifier::new("claude-code"),
		name: AGENT.to_owned(),
		icon: Some(mark.into()),
		state: AgentState::Installed,
		hint: None,
		plugin: PluginIdentifier::new("claude-code"),
		version: Some("2.1.339".to_owned()),
		models: recorded_models(CLAUDE_CODE_MODELS, "/offer/models"),
	};
}

/// Pi, installed, with the mark of its plugin and the models that it listed.
#[must_use]
pub fn pi() -> Agent {
	static MARK: OnceLock<OwnedIcon> = OnceLock::new();

	let mark = plugin_mark(&MARK, "pi", include_str!("../../../jade-plugin-pi/icon.svg"));

	return Agent {
		identifier: AgentIdentifier::new("pi"),
		name: "Pi".to_owned(),
		icon: Some(mark.into()),
		state: AgentState::Installed,
		hint: None,
		plugin: PluginIdentifier::new("pi"),
		version: Some("0.74.0".to_owned()),
		models: recorded_models(PI_MODELS, "/expect"),
	};
}

/// A project named `name`, whose identifier is its name, in a folder that exists.
#[must_use]
pub fn project(name: &str) -> Project {
	return Project {
		identifier: ProjectIdentifier::new(name),
		name: name.to_owned(),
		folder: ["/Users/person/Developer/", name].concat(),
		folder_exists: true,
	};
}

/// `minutes` before [`NOW`].
const fn minutes_ago(minutes: u64) -> Timestamp {
	return Timestamp(NOW.0 - minutes * MINUTE);
}

/// An active session of Claude Code in [`PROJECT`], that changed 12 minutes ago.
#[must_use]
pub fn session(identifier: &str, title: &str) -> Session {
	return Session {
		identifier: SessionIdentifier::new(identifier),
		agent: claude_code().identifier,
		agent_session: None,
		project: Some(ProjectIdentifier::new(PROJECT)),
		title: Some(title.to_owned()),
		state: SessionState::Active,
		waiting_for_person: false,
		settles_after_turn: false,
		error: None,
		created_at: minutes_ago(60),
		updated_at: minutes_ago(12),
		lines_added: 86,
		lines_removed: 40,
	};
}

fn with_project(sessions: Vec<Session>) -> ShellState {
	return ShellState {
		profile: "Personal".to_owned(),
		sessions,
		projects: vec![project(PROJECT)],
		agents: vec![claude_code(), pi()],
		connection: ConnectionState::Connected,
		now: NOW,
		..ShellState::default()
	};
}

/// A profile with no project.
#[must_use]
pub fn first_open() -> ShellState {
	return ShellState { connection: ConnectionState::Connected, now: NOW, ..ShellState::default() };
}

/// One session with a running turn, one idle and one settled.
#[must_use]
pub fn groups_by_state() -> ShellState {
	let running = Session {
		state: SessionState::Working,
		lines_added: 412,
		lines_removed: 0,
		..session("running", "Port the file manager to Linux")
	};

	let settled = Session {
		state: SessionState::Settled,
		updated_at: minutes_ago(24 * 60),
		..session("settled", "Pick the engine for the Rune client")
	};

	return with_project(vec![running, session("idle", "Review the Effect 4 upgrade"), settled]);
}

/// One idle session, whose turn can start.
#[must_use]
pub fn idle_session() -> ShellState {
	return with_project(vec![session(IDLE_IDENTIFIER, "Review the Effect 4 upgrade")]);
}

/// The list of the index after the session of [`idle_session`] moved to `state`, as the host sends it when a turn
/// starts or ends.
#[must_use]
pub fn idle_session_in(state: SessionState) -> Listing<Session> {
	let session = Session { state, ..session(IDLE_IDENTIFIER, "Review the Effect 4 upgrade") };

	return Listing { entries: vec![session], status: ListStatus::Ready };
}

/// One session, with a title, a project, an agent, a time and counts of lines.
#[must_use]
pub fn row() -> ShellState {
	return with_project(vec![session("row", "Review the Effect 4 upgrade")]);
}

/// One session of Pi that changed no line.
#[must_use]
pub fn quiet_row() -> ShellState {
	let quiet = Session {
		lines_added: 0,
		lines_removed: 0,
		agent: pi().identifier,
		..session("quiet", "Sketch the settings screen")
	};

	return with_project(vec![quiet]);
}

/// A running turn that waits on a permission request, and a running turn that does not.
#[must_use]
pub fn waiting_for_person() -> ShellState {
	let waiting = Session {
		state: SessionState::Working,
		waiting_for_person: true,
		..session("waiting", "Delete the build directory")
	};

	let running = Session { state: SessionState::Working, ..session("running", "Port the file manager to Linux") };

	return with_project(vec![waiting, running]);
}

/// One row of [`long_list`].
struct LongRow {
	project: &'static str,
	title: &'static str,
	agent: AgentKind,
	minutes_ago: u64,
	added: u64,
	removed: u64,
	group: Group,
}

#[derive(Clone, Copy)]
enum AgentKind {
	ClaudeCode,
	Pi,
}

impl AgentKind {
	fn identifier(self) -> AgentIdentifier {
		return match self {
			Self::ClaudeCode => claude_code().identifier,
			Self::Pi => pi().identifier,
		};
	}
}

/// Where a row of [`long_list`] shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
	Active,
	Waiting,
	Working,
	Settled,
}

impl Group {
	const fn state(self) -> SessionState {
		return match self {
			Self::Waiting | Self::Working => SessionState::Working,
			Self::Active => SessionState::Active,
			Self::Settled => SessionState::Settled,
		};
	}
}

const fn long_row(
	project: &'static str,
	title: &'static str,
	agent: AgentKind,
	minutes_ago: u64,
	(added, removed): (u64, u64),
	group: Group,
) -> LongRow {
	return LongRow { project, title, agent, minutes_ago, added, removed, group };
}

const HOUR: u64 = 60;
const DAY: u64 = 24 * HOUR;

const LONG_LIST: [LongRow; 24] = {
	use AgentKind::ClaudeCode;
	use AgentKind::Pi;
	use Group::Active;
	use Group::Settled;
	use Group::Waiting;
	use Group::Working;

	[
		long_row("ade", "Prototype the session screen", ClaudeCode, 3, (0, 0), Waiting),
		long_row("monodrive", "Review the Effect 4 upgrade", ClaudeCode, 12, (86, 40), Active),
		long_row("ade", "Pick the engine for the Rune client", ClaudeCode, DAY, (0, 0), Active),
		long_row("jade", "Draw the rows of the sidebar", Pi, 34, (318, 122), Active),
		long_row("rune", "Measure the text cache on a cold start", ClaudeCode, 95, (12, 3), Active),
		long_row("relate", "Explain the planner of a slow query", Pi, 5 * HOUR, (0, 0), Active),
		long_row("website", "Rewrite the pricing page", ClaudeCode, 26 * HOUR, (204, 187), Active),
		long_row("monodrive", "Port the file manager to Linux", ClaudeCode, 112, (412, 0), Working),
		long_row("jade", "Count the lines of a diff in the host", Pi, 2, (57, 9), Working),
		long_row("rune", "Fix the caret after an emoji", ClaudeCode, 8, (0, 14), Working),
		long_row("ade", "Wire the composer to the agent", ClaudeCode, 1, (0, 0), Waiting),
		long_row("relate", "Add a vector index to the graph", ClaudeCode, 3 * DAY, (1_204, 310), Active),
		long_row("website", "Compress the hero images", Pi, 9 * DAY, (0, 2), Active),
		long_row("monodrive", "Sync the thumbnails in the background", ClaudeCode, 44, (73, 18), Active),
		long_row("jade", "Show the state of the connection", ClaudeCode, 2 * DAY, (141, 66), Settled),
		long_row("rune", "Ship the Playground stories", Pi, 4 * DAY, (512, 98), Settled),
		long_row("ade", "Use the words of the glossary", ClaudeCode, 15 * DAY, (33, 33), Settled),
		long_row("monodrive", "Drop the old upload queue", ClaudeCode, 6 * DAY, (0, 940), Settled),
		long_row("jade", "Generate the Reicon icons", ClaudeCode, DAY, (2_310, 41), Settled),
		long_row("relate", "Document the markdown mode", Pi, 40 * DAY, (88, 12), Settled),
		long_row("website", "Move the blog to the new theme", ClaudeCode, 8 * DAY, (640, 702), Settled),
		long_row("rune", "Bisect the flicker on resize", ClaudeCode, 5 * DAY, (6, 6), Settled),
		long_row("ade", "Try a third layout for focus mode", Pi, 12 * DAY, (0, 0), Settled),
		long_row("jade", "Plan the session view", ClaudeCode, 20 * DAY, (24, 0), Settled),
	]
};

/// A profile with many sessions over several projects and agents, in every group.
#[must_use]
pub fn long_list() -> ShellState {
	let sessions = LONG_LIST
		.iter()
		.enumerate()
		.map(|(index, row)| {
			return Session {
				identifier: SessionIdentifier::new(format!("long-{index}")),
				agent: row.agent.identifier(),
				project: Some(ProjectIdentifier::new(row.project)),
				state: row.group.state(),
				waiting_for_person: row.group == Group::Waiting,
				updated_at: minutes_ago(row.minutes_ago),
				lines_added: row.added,
				lines_removed: row.removed,
				..session("", row.title)
			};
		})
		.collect();

	let mut projects: Vec<Project> = Vec::with_capacity(LONG_LIST.len());

	for row in &LONG_LIST {
		if !projects.iter().any(|known| known.name == row.project) {
			projects.push(project(row.project));
		}
	}

	return ShellState { projects, ..with_project(sessions) };
}

/// The view that starts a session, with two projects, Claude Code ready and Pi waiting for a sign-in.
#[must_use]
pub fn new_session() -> ShellState {
	let mut state = row();

	state.projects.push(project("rune"));
	state.agents[1].state = AgentState::SignInRequired;
	state.agents[1].hint = Some("Run pi in a terminal and sign in".to_owned());
	state.main = MainView::NewSession(Box::default());

	return state;
}

/// The view that starts a session, with both agents ready, a prompt written, `effort` picked on Claude Code's Opus,
/// and `choosing` open.
fn new_session_on_opus(effort: Option<&str>, choosing: Option<NewSessionList>) -> ShellState {
	let mut state = row();
	let composer = Composer { draft: TextEdit::new("Add a dark theme to the settings screen"), ..Composer::default() };

	state.projects.push(project("rune"));
	state.main = MainView::NewSession(Box::new(NewSession {
		pick: Some(ModelPick {
			agent: claude_code().identifier,
			model: Some("opus".to_owned()),
			effort: effort.map(str::to_owned),
		}),
		composer,
		choosing,
		..NewSession::default()
	}));

	return state;
}

/// The view that starts a session, with the models of both agents open.
#[must_use]
pub fn new_session_models() -> ShellState {
	return new_session_on_opus(Some("high"), Some(NewSessionList::Models));
}

/// The view of [`new_session`], with Pi waiting for a sign-in, and the list of models open.
#[must_use]
pub fn new_session_agent_to_sign_in() -> ShellState {
	let mut state = new_session();

	if let MainView::NewSession(new) = &mut state.main {
		new.choosing = Some(NewSessionList::Models);
	}

	return state;
}

/// The view that starts a session, with the effort slider open on the agent's own effort.
#[must_use]
pub fn new_session_default_effort() -> ShellState {
	return new_session_on_opus(None, Some(NewSessionList::Efforts));
}

/// The view that starts a session, with the effort slider open on High.
#[must_use]
pub fn new_session_effort() -> ShellState {
	return new_session_on_opus(Some("high"), Some(NewSessionList::Efforts));
}

/// The view that starts a session, with the effort slider open on the most that Opus can do.
#[must_use]
pub fn new_session_top_effort() -> ShellState {
	return new_session_on_opus(Some("max"), Some(NewSessionList::Efforts));
}

/// The state of a real session of Claude Code that recorded two tasks in its plan, wrote a file and edited it (T-0015).
pub const CLAUDE_CODE_EDITS_AND_PLAN: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-edits-and-plan.expected.json");

/// The state of a real session of Pi that read a file, edited it and wrote another.
pub const PI_EDIT_AND_WRITE: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/pi-edit-and-write.expected.json");

/// The state of a real session of Claude Code that ran a command and answered.
pub const CLAUDE_CODE_REPLY_WITH_TOOL: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-reply-with-tool.expected.json");

/// The state of a real session of Claude Code whose first turn the person cancelled while a command ran, and that
/// answered the next prompt.
pub const CLAUDE_CODE_CANCELLED_WHILE_RUNNING: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-cancelled-while-running.expected.json");

/// The state of a real session of Pi that offers two models.
pub const PI_CONFIGURATION: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/pi-configuration.expected.json");

/// The state of a real session of Claude Code that asked to run a command, which the person allowed.
pub const CLAUDE_CODE_PERMISSION_ALLOWED: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-permission-allowed.expected.json");

/// The updates of [`CLAUDE_CODE_PERMISSION_ALLOWED`], with its permission request while it waited.
pub const CLAUDE_CODE_PERMISSION_ALLOWED_UPDATES: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-permission-allowed.jsonl");

/// A recorded state of a session.
///
/// # Panics
///
/// When the recording is not a state of a session, which a test of `jade-client` would catch first.
#[must_use]
pub fn recorded(recording: &str) -> SessionSnapshot {
	return serde_json::from_str(recording).expect("a recording of jade-client holds the state of a session");
}

/// The state of a real session of Pi whose extension asked a choice of three colours, a confirmation, a name and notes
/// of several lines.
pub const PI_EXTENSION_DIALOGS: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/pi-extension-dialogs.expected.json");

/// The updates of [`PI_EXTENSION_DIALOGS`], with each question while it waited.
pub const PI_EXTENSION_DIALOGS_UPDATES: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/pi-extension-dialogs.jsonl");

/// The state of a real session of Claude Code that asked which of two colours the person prefers.
pub const CLAUDE_CODE_QUESTION: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-question.expected.json");

/// The updates of [`CLAUDE_CODE_QUESTION`], with its question while it waited.
pub const CLAUDE_CODE_QUESTION_UPDATES: &str =
	include_str!("../../../jade-client/src/session/tests/recordings/claude-code-question.jsonl");

/// The asks of a recording of `jade-client` while they waited, in the order the agent asked them.
///
/// # Panics
///
/// When a line of the recording is not an update, which a test of `jade-client` would catch first.
#[must_use]
pub fn recorded_asks(updates: &str) -> Vec<Ask> {
	return updates
		.lines()
		.filter_map(|line| {
			let step: serde_json::Value = serde_json::from_str(line).expect("a line of a recording is JSON");
			let update =
				serde_json::from_value(step["payload"].clone()).expect("a line of a recording holds an update");

			return match update {
				Update::SessionPermissionRequest(request) if request.status == PermissionRequestStatus::Pending => {
					Some(Ask::Permission(PermissionRequest {
						identifier: request.request,
						tool_call: request.tool_call,
						title: request.title,
						options: request.options,
						status: request.status,
						selected_option: request.selected_option,
						answered_by: request.answered_by,
					}))
				}
				Update::SessionQuestion(question) if question.status == QuestionStatus::Pending => {
					Some(Ask::Question(Question {
						identifier: question.question,
						title: question.title,
						detail: question.detail,
						input: question.input,
						status: question.status,
						answer: question.answer,
						answered_by: question.answered_by,
					}))
				}
				_ => None,
			};
		})
		.collect();
}

/// The recorded state `snapshot` at the moment its agent waits for `asks`.
///
/// The turn started 42 seconds before the moment of the fixtures and waits, the agent has not answered yet, and the
/// tool call that a request is about waits too.
#[must_use]
pub fn waiting_on(mut snapshot: SessionSnapshot, asks: impl IntoIterator<Item = Ask>) -> SessionSnapshot {
	snapshot.transcript.retain(|entry| return !matches!(entry, TranscriptEntry::Message(message) if message.role == jade_protocol::MessageRole::Assistant));
	snapshot.turn = jade_protocol::Turn { state: TurnState::WaitingForAnswer, stop_reason: None };
	snapshot.details.state = SessionState::Working;
	snapshot.details.waiting_for_person = true;

	for times in &mut snapshot.turn_times {
		times.started_at = Timestamp(NOW.0 - 42_000);
		times.ended_at = None;
	}

	for ask in asks {
		match ask {
			Ask::Permission(request) => {
				for entry in &mut snapshot.transcript {
					if let TranscriptEntry::ToolCall(tool_call) = entry
						&& request.tool_call.as_ref() == Some(&tool_call.identifier)
					{
						tool_call.status = ToolCallStatus::Pending;
					}
				}

				snapshot.permission_requests.push(request);
			}
			Ask::Question(question) => snapshot.questions.push(question),
		}
	}

	return snapshot;
}

/// Claude Code's session of [`CLAUDE_CODE_PERMISSION_ALLOWED`] while its request to run a command waits.
#[must_use]
pub fn permission_request() -> SessionSnapshot {
	return waiting_on(recorded(CLAUDE_CODE_PERMISSION_ALLOWED), recorded_asks(CLAUDE_CODE_PERMISSION_ALLOWED_UPDATES));
}

/// The session of [`permission_request`], open.
#[must_use]
pub fn claude_code_permission_request() -> ShellState {
	return open(permission_request());
}

/// The session of [`permission_request`] after a client named Phone allowed the request while the window showed it.
#[must_use]
pub fn answered_elsewhere() -> ShellState {
	let waiting = permission_request();
	let identifier = waiting.details.identifier.clone();
	let mut state = open(waiting.clone());
	let mut answered = waiting;

	let closed = std::mem::take(&mut answered.permission_requests)
		.into_iter()
		.map(|mut request| {
			request.status = PermissionRequestStatus::Answered;
			request.selected_option = request.options.first().map(|option| return option.identifier.clone());
			request.answered_by = Some(Answerer { name: Some("Phone".to_owned()) });

			return Ask::Permission(request);
		})
		.collect();

	answered.turn.state = TurnState::Running;
	answered.details.waiting_for_person = false;
	state.show_sessions(Listing { entries: vec![answered.details.clone()], status: ListStatus::Ready });
	state.show_reading(&identifier, SessionReading { state: Some(answered), status: SessionStatus::Ready, closed });

	return state;
}

/// Pi's session of [`PI_EXTENSION_DIALOGS`] while the question at `index` waits: 0 is the choice of a colour, 1 the
/// confirmation, 2 the name and 3 the notes.
#[must_use]
pub fn pi_dialog(index: usize) -> SessionSnapshot {
	let question = recorded_asks(PI_EXTENSION_DIALOGS_UPDATES).into_iter().nth(index);

	return waiting_on(recorded(PI_EXTENSION_DIALOGS), question);
}

/// The session of [`pi_dialog`], open.
#[must_use]
pub fn pi_question(index: usize) -> ShellState {
	return open(pi_dialog(index));
}

/// Pi asks which of three colours the person wants.
#[must_use]
pub fn pi_choice_question() -> ShellState {
	return pi_question(0);
}

/// Pi asks whether to keep going.
#[must_use]
pub fn pi_confirmation_question() -> ShellState {
	return pi_question(1);
}

/// Pi asks for a name, with a hint in the empty field.
#[must_use]
pub fn pi_text_question() -> ShellState {
	return pi_question(2);
}

/// Pi asks for notes of several lines, and gives the text that the field starts with.
#[must_use]
pub fn pi_editor_question() -> ShellState {
	return pi_question(3);
}

/// Claude Code's session of [`CLAUDE_CODE_QUESTION`] while its question waits.
#[must_use]
pub fn question() -> SessionSnapshot {
	return waiting_on(recorded(CLAUDE_CODE_QUESTION), recorded_asks(CLAUDE_CODE_QUESTION_UPDATES));
}

/// The session of [`question`], open.
#[must_use]
pub fn claude_code_question() -> ShellState {
	return open(question());
}

/// The session of [`question`], with a question that takes several of its options, as Claude Code asks with
/// `multiSelect`, open, and Blue ticked.
#[must_use]
pub fn claude_code_multiple_choice() -> ShellState {
	let mut snapshot = question();

	for question in &mut snapshot.questions {
		if let QuestionInput::Choice(choice) = &mut question.input {
			choice.multiple = true;
		}
	}

	let asked = snapshot.questions.first().map(|question| return question.identifier.clone());
	let mut state = open(snapshot);

	if let Some(asked) = asked {
		state.toggle_pick(&asked, &QuestionOptionIdentifier::new("1"));
	}

	return state;
}

/// The shell with `snapshot` open in the main area, as the controller shows it, in a project named jade.
#[must_use]
pub fn open(snapshot: SessionSnapshot) -> ShellState {
	let identifier = snapshot.details.identifier.clone();
	let projects = snapshot
		.details
		.project
		.iter()
		.map(|identifier| Project { identifier: identifier.clone(), ..project("jade") })
		.collect();

	let mut state = ShellState { sessions: vec![snapshot.details.clone()], projects, ..with_project(Vec::new()) };

	state.open(identifier.clone());
	state.show_reading(
		&identifier,
		SessionReading { state: Some(snapshot), status: SessionStatus::Ready, closed: Vec::new() },
	);

	return state;
}

/// Claude Code's session of [`CLAUDE_CODE_EDITS_AND_PLAN`], open.
#[must_use]
pub fn claude_code_edits_and_plan() -> ShellState {
	return open(recorded(CLAUDE_CODE_EDITS_AND_PLAN));
}

/// Claude Code's session of [`CLAUDE_CODE_EDITS_AND_PLAN`], open, with the sidebar hidden.
#[must_use]
pub fn sidebar_hidden() -> ShellState {
	let mut state = claude_code_edits_and_plan();

	state.sidebar.set_open(false);

	return state;
}

/// Claude Code's session of [`CLAUDE_CODE_CANCELLED_WHILE_RUNNING`], open.
#[must_use]
pub fn claude_code_cancelled_while_running() -> ShellState {
	return open(recorded(CLAUDE_CODE_CANCELLED_WHILE_RUNNING));
}

/// Pi's session of [`PI_EDIT_AND_WRITE`], open.
#[must_use]
pub fn pi_edit_and_write() -> ShellState {
	return open(recorded(PI_EDIT_AND_WRITE));
}

/// Claude Code's session of [`CLAUDE_CODE_REPLY_WITH_TOOL`] while its command runs, before it answers.
#[must_use]
pub fn running_turn() -> SessionSnapshot {
	let mut snapshot = recorded(CLAUDE_CODE_REPLY_WITH_TOOL);

	snapshot.transcript.retain(|entry| return !matches!(entry, TranscriptEntry::Message(message) if message.role == jade_protocol::MessageRole::Assistant));

	for entry in &mut snapshot.transcript {
		if let TranscriptEntry::ToolCall(tool_call) = entry {
			tool_call.status = ToolCallStatus::Running;
		}
	}

	snapshot.turn = jade_protocol::Turn { state: TurnState::Running, stop_reason: None };

	// The turn started 42 seconds before the moment of the fixtures, and has not ended.
	for times in &mut snapshot.turn_times {
		times.started_at = Timestamp(NOW.0 - 42_000);
		times.ended_at = None;
	}

	snapshot.details.state = SessionState::Working;

	return snapshot;
}

/// The session of [`running_turn`], open.
#[must_use]
pub fn open_running_turn() -> ShellState {
	return open(running_turn());
}

/// Pi's session of [`PI_CONFIGURATION`], whose agent offers models and thinking levels, open.
#[must_use]
pub fn pi_configuration() -> ShellState {
	return open(recorded(PI_CONFIGURATION));
}

/// Claude Code's session of [`CLAUDE_CODE_EDITS_AND_PLAN`], with three slash commands, open.
#[must_use]
pub fn with_slash_commands() -> ShellState {
	let mut snapshot = recorded(CLAUDE_CODE_EDITS_AND_PLAN);
	let command = |name: &str, description: &str, input_hint: Option<&str>| {
		return SlashCommand {
			name: name.to_owned(),
			description: description.to_owned(),
			input_hint: input_hint.map(str::to_owned),
		};
	};

	snapshot.slash_commands = vec![
		command("review", "Review the changes of the branch", None),
		command("compact", "Summarize the conversation to free context", Some("what to keep")),
		command("clear", "Start the conversation again", None),
	];

	return open(snapshot);
}

/// The session of [`with_slash_commands`], with a slash and a letter typed, which open the list of commands.
#[must_use]
pub fn completing_a_command() -> ShellState {
	let mut state = with_slash_commands();

	if let Some(identifier) = state.open_session().map(|open| return open.identifier.clone()) {
		state.composer_mut(&identifier).draft = TextEdit::new("/c");
	}

	return state;
}

/// Claude Code's session of [`CLAUDE_CODE_EDITS_AND_PLAN`], with the dialog that asks to confirm that it goes.
#[must_use]
pub fn confirming_delete() -> ShellState {
	let mut state = claude_code_edits_and_plan();

	state.ask_to_delete();

	return state;
}

/// Claude Code's session of [`CLAUDE_CODE_EDITS_AND_PLAN`], with a prompt that the host lost when it restarted.
#[must_use]
pub fn prompt_not_sent() -> ShellState {
	let mut state = claude_code_edits_and_plan();
	let refusal = Refusal::new("The host restarted before it answered, so this was not sent again");

	if let Some(identifier) = state.open_session().map(|open| return open.identifier.clone()) {
		*state.composer_mut(&identifier) = Composer {
			draft: TextEdit::new("Add a third task"),
			delivery: Delivery::NotSent(refusal),
			..Composer::default()
		};
	}

	return state;
}

/// The long list with a search typed in the field, which keeps the rows whose title or project holds it.
#[must_use]
pub fn searching() -> ShellState {
	return ShellState { search: TextEdit::new(SEARCH), ..long_list() };
}

fn with_connection(connection: ConnectionState) -> ShellState {
	return ShellState { connection, ..first_open() };
}

/// The application looks for a host, or waits for the one that it started.
#[must_use]
pub fn connecting() -> ShellState {
	return with_connection(ConnectionState::Connecting);
}

/// The application lost its host, and tries again.
#[must_use]
pub fn reconnecting() -> ShellState {
	return with_connection(ConnectionState::Reconnecting);
}

/// A host that speaks versions 2 to 3 of the protocol, and an application that speaks version 1.
#[must_use]
pub fn version_not_supported() -> ShellState {
	let version = |number| return ProtocolVersion(number);

	return with_connection(ConnectionState::VersionNotSupported {
		application: VersionRange { minimum: version(1), maximum: version(1) },
		host: VersionRange { minimum: version(2), maximum: version(3) },
	});
}

/// The host that the application started exited at once.
#[must_use]
pub fn host_did_not_start() -> ShellState {
	return with_connection(ConnectionState::HostDidNotStart {
		reason: "jade: a host is already running for the state directory /Users/person/.local/state/jade".to_owned(),
		log_file: Some(PathBuf::from("/Users/person/.local/state/jade/logs/host.log")),
	});
}

/// A setting of a fixture, with no description and no problem.
fn setting(key: &str, title: &str, source: SettingSource, control: SettingControl) -> Setting {
	return Setting { key: key.to_owned(), title: title.to_owned(), description: None, source, control, problem: None };
}

/// The standard settings of an agent whose program is `program`, with their defaults, as the host describes them
/// (D-0085).
fn standard_settings(program: &str) -> [Setting; 3] {
	let program = TextSettingControl { value: program.to_owned(), default: program.to_owned(), choices: Vec::new() };

	return [
		Setting {
			description: Some(
				"The program that starts the agent. A name without a slash is searched on the host's PATH.".to_owned(),
			),
			..setting("program", "Program", SettingSource::Default, SettingControl::Text(program))
		},
		Setting {
			description: Some("Arguments that go after the ones of the plugin.".to_owned()),
			..setting(
				"arguments",
				"Arguments",
				SettingSource::Default,
				SettingControl::Arguments(ArgumentsSettingControl { value: Vec::new() }),
			)
		},
		Setting {
			description: Some("Variables for this agent only. They win over the ones of the plugin.".to_owned()),
			..setting(
				"environment",
				"Variables",
				SettingSource::Default,
				SettingControl::Variables(VariablesSettingControl { value: BTreeMap::new() }),
			)
		},
	];
}

/// The settings of the two built-in plugins, as the host lists them.
///
/// The configuration file sets the arguments of Claude Code, the profile keeps a variable of Pi, and Pi declares a
/// setting of each type after its standard ones.
#[must_use]
pub fn plugin_settings() -> Vec<PluginSettings> {
	let mut claude_code = standard_settings("claude");

	claude_code[1].source = SettingSource::File;
	claude_code[1].control =
		SettingControl::Arguments(ArgumentsSettingControl { value: vec!["--model".to_owned(), "sonnet".to_owned()] });

	let mut pi = standard_settings("pi");

	pi[2].source = SettingSource::Profile;
	pi[2].control = SettingControl::Variables(VariablesSettingControl {
		value: BTreeMap::from([("JADE_PROOF".to_owned(), "1".to_owned())]),
	});

	let theme = TextSettingControl {
		value: "dark".to_owned(),
		default: "dark".to_owned(),
		choices: [("dark", "Dark"), ("light", "Light")]
			.map(|(value, label)| return SettingChoice { value: value.to_owned(), label: label.to_owned() })
			.into(),
	};

	let declared = [
		Setting {
			description: Some("How the agent draws its own output.".to_owned()),
			..setting("theme", "Theme", SettingSource::Default, SettingControl::Text(theme))
		},
		setting(
			"temperature",
			"Temperature",
			SettingSource::Default,
			SettingControl::Number(NumberSettingControl {
				value: 0.7,
				default: 0.7,
				minimum: Some(0.0),
				maximum: Some(2.0),
			}),
		),
		setting(
			"turns",
			"Most turns",
			SettingSource::Profile,
			SettingControl::Integer(IntegerSettingControl { value: 40, default: 20, minimum: Some(1), maximum: None }),
		),
		Setting {
			description: Some("Keep a log of every request to the model.".to_owned()),
			..setting(
				"verbose",
				"Verbose",
				SettingSource::Default,
				SettingControl::Boolean(BooleanSettingControl { value: false, default: false }),
			)
		},
	];

	return vec![
		PluginSettings {
			plugin: PluginIdentifier::new("claude-code"),
			version: "0.1.0".to_owned(),
			built_in: true,
			settings: claude_code.into(),
		},
		PluginSettings {
			plugin: PluginIdentifier::new("pi"),
			version: "0.1.0".to_owned(),
			built_in: true,
			settings: declared.into_iter().chain(pi).collect(),
		},
	];
}

/// The settings window over a session, on the list of plugins, with Claude Code installed and Pi waiting for a sign-in.
#[must_use]
pub fn settings_window() -> ShellState {
	let mut state = row();

	state.agents[1].state = AgentState::SignInRequired;
	state.agents[1].hint = Some("Run pi in a terminal and sign in".to_owned());
	state.settings = plugin_settings();
	state.settings_window =
		Some(SettingsWindow { page: SettingsPage::Plugins { open: None }, ..SettingsWindow::default() });

	return state;
}

/// The settings window of [`settings_window`], on the Appearance page, where it opens.
#[must_use]
pub fn settings_appearance() -> ShellState {
	let mut state = settings_window();

	state.settings_window = Some(SettingsWindow::default());

	return state;
}

/// The settings window of [`settings_window`], on the page of the plugin `identifier`.
#[must_use]
pub fn settings_plugin(identifier: &str) -> ShellState {
	let mut state = settings_window();
	let page = SettingsPage::Plugins { open: Some(PluginIdentifier::new(identifier)) };

	state.settings_window = Some(SettingsWindow { page, ..SettingsWindow::default() });

	return state;
}
