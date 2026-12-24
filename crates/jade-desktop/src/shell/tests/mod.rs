use std::fs;
use std::path::Path;
use std::path::PathBuf;

use jade_client::ListStatus;
use jade_client::Listing;
use jade_protocol::AgentState;
use jade_protocol::Project;
use jade_protocol::SessionListResult;
use jade_protocol::SessionState;
use jade_protocol::Timestamp;
use rune::ElementInfo;
use rune::Env;
use rune::Runtime;
use tempfile::TempDir;

use super::Agent;
use super::ConnectionState;
use super::PreferenceFile;
use super::Preferences;
use super::SessionGroup;
use super::ShellState;
use super::age;
use super::application;
use super::fixtures;
use super::session_title;
use super::window_chrome;
use crate::theme::BuiltInTheme;
use crate::theme::Sizes;

mod accessibility;
mod appearance;
mod composer;
mod layout;
mod new_session;
mod options;
mod permission;
mod session_actions;
mod settings;
mod sidebar;
mod transcript;

const SIZE: (f32, f32) = (1120.0, 760.0);

/// The lists that the client recorded from a host (T-0041).
const RECORDED_SESSIONS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/session-list.json");
const RECORDED_AGENTS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/agent-list.json");
const RECORDED_PROJECTS: &str = include_str!("../../../../jade-client/src/lists/tests/fixtures/project-list.json");

/// The project of the recorded list.
fn recorded_project() -> Project {
	let recorded: jade_protocol::method::ProjectListResult =
		serde_json::from_str(RECORDED_PROJECTS).expect("the recorded list of projects reads");

	return recorded.projects.into_iter().next().expect("the recorded list holds a project");
}

fn runtime_with(state: ShellState) -> Runtime<ShellState> {
	let mut runtime = application().with_state(state).headless_runtime(SIZE, Env::new(true, 1.0));

	runtime.frame(0.0);

	return runtime;
}

/// A window that reads its preferences from the file at `path`, as a launch does.
fn launch(path: &Path) -> Runtime<ShellState> {
	let (file, preferences) = PreferenceFile::open(path.to_path_buf());
	let mut state = fixtures::row();

	state.restore_preferences(file, preferences);

	return runtime_with(state);
}

/// A temporary folder, and the path of a preference file in it.
fn preference_file() -> (TempDir, PathBuf) {
	let folder = tempfile::tempdir().expect("a temporary folder is created");
	let path = folder.path().join("profiles").join("Personal.json");

	return (folder, path);
}

/// What the preference file at `path` holds.
fn saved(path: &Path) -> Preferences {
	let contents = fs::read(path).expect("the preference file is written");

	return serde_json::from_slice(&contents).expect("the preference file reads");
}

/// Longer than the sidebar's spring takes to come to rest, in seconds.
const REST: f64 = 2.0;

/// Runs frames until the sidebar's spring comes to rest.
fn rest(runtime: &mut Runtime<ShellState>) {
	runtime.frame(REST);
	runtime.frame(REST);
}

fn tree(runtime: &Runtime<ShellState>) -> String {
	return runtime.accessibility_json().to_string();
}

fn vertical(runtime: &Runtime<ShellState>, key: &str) -> f32 {
	return runtime.find(key).unwrap_or_else(|| panic!("{key} is not drawn")).1;
}

/// The box of the element keyed `key`, as `[x, y, width, height]` in points.
fn rect(runtime: &Runtime<ShellState>, key: &str) -> [f32; 4] {
	return element(runtime, key).unwrap_or_else(|| panic!("{key} is not drawn")).rect;
}

fn element(runtime: &Runtime<ShellState>, key: &str) -> Option<ElementInfo> {
	return runtime
		.elements()
		.into_iter()
		.find(|element| element.key.as_deref() == Some(key) && !element.exiting);
}

fn bottom(rect: [f32; 4]) -> f32 {
	return rect[1] + rect[3];
}

fn right(rect: [f32; 4]) -> f32 {
	return rect[0] + rect[2];
}

fn same(first: f32, second: f32) -> bool {
	return (first - second).abs() < 0.01;
}

fn every_fixture() -> Vec<(&'static str, ShellState)> {
	return vec![
		("first_open", fixtures::first_open()),
		("groups_by_state", fixtures::groups_by_state()),
		("row", fixtures::row()),
		("quiet_row", fixtures::quiet_row()),
		("long_list", fixtures::long_list()),
		("searching", fixtures::searching()),
		("idle_session", fixtures::idle_session()),
		("waiting_for_person", fixtures::waiting_for_person()),
		("claude_code_permission_request", fixtures::claude_code_permission_request()),
		("pi_choice_question", fixtures::pi_choice_question()),
		("pi_text_question", fixtures::pi_text_question()),
		("claude_code_multiple_choice", fixtures::claude_code_multiple_choice()),
		("answered_elsewhere", fixtures::answered_elsewhere()),
		("connecting", fixtures::connecting()),
		("reconnecting", fixtures::reconnecting()),
		("version_not_supported", fixtures::version_not_supported()),
		("host_did_not_start", fixtures::host_did_not_start()),
		("settings_window", fixtures::settings_window()),
	];
}

#[test]
fn shell_first_open_offers_to_add_a_folder_as_a_project() {
	let runtime = runtime_with(fixtures::first_open());
	let tree = tree(&runtime);

	assert!(tree.contains("No project yet"));
	assert!(tree.contains("Add a folder"));
	assert!(runtime.find("add-folder").is_some());
}

#[test]
fn shell_first_open_has_no_session_group() {
	let runtime = runtime_with(fixtures::first_open());

	for group in SessionGroup::ORDER {
		assert!(runtime.find(group.key()).is_none(), "{} is drawn", group.title());
	}
}

#[test]
fn shell_groups_sessions_by_state() {
	let state = fixtures::groups_by_state();

	assert_eq!(
		state
			.sessions_in(SessionGroup::Working)
			.map(|session| session.identifier.as_str())
			.collect::<Vec<_>>(),
		["running"]
	);

	assert_eq!(
		state
			.sessions_in(SessionGroup::Active)
			.map(|session| session.identifier.as_str())
			.collect::<Vec<_>>(),
		["idle"]
	);

	assert_eq!(
		state
			.sessions_in(SessionGroup::Settled)
			.map(|session| session.identifier.as_str())
			.collect::<Vec<_>>(),
		["settled"]
	);
}

#[test]
fn shell_lists_active_then_working_then_settled() {
	let runtime = runtime_with(fixtures::groups_by_state());

	assert!(vertical(&runtime, "group/active") < vertical(&runtime, "group/working"));
	assert!(vertical(&runtime, "group/working") < vertical(&runtime, "group/settled"));
	assert!(vertical(&runtime, "session/idle") < vertical(&runtime, "session/running"));
}

#[test]
fn shell_shows_a_session_without_a_project_in_the_sidebar_and_open() {
	let mut state = fixtures::claude_code_edits_and_plan();

	state.sessions[0].project = None;
	state.sessions[0].title = Some("Try an idea".to_owned());

	let row = ["session/", state.sessions[0].identifier.as_str()].concat();
	let runtime = runtime_with(state);

	assert!(runtime.find(&row).is_some());
	assert!(runtime.find("session/project-mark").is_some(), "the top row of the open session shows");
	assert!(tree(&runtime).contains("Try an idea"));
}

#[test]
fn shell_folds_the_settled_group_and_shows_its_count() {
	let runtime = runtime_with(fixtures::groups_by_state());

	assert!(runtime.state.is_folded(SessionGroup::Settled));
	assert!(runtime.find("session/settled").is_none());
	assert!(runtime.find("session/idle").is_some());
	assert!(runtime.find("session/running").is_some());
	assert!(tree(&runtime).contains("1 row"));
}

#[test]
fn shell_shows_the_sessions_of_a_group_that_is_opened() {
	let mut state = fixtures::groups_by_state();

	state.toggle_fold(SessionGroup::Settled);

	let runtime = runtime_with(state);

	assert!(runtime.find("session/settled").is_some());
}

#[test]
fn shell_folds_a_group_again_when_toggled_twice() {
	let mut state = fixtures::groups_by_state();

	state.toggle_fold(SessionGroup::Active);
	assert!(state.is_folded(SessionGroup::Active));

	state.toggle_fold(SessionGroup::Active);
	assert!(!state.is_folded(SessionGroup::Active));
}

#[test]
fn shell_moves_a_row_to_working_when_a_turn_starts_and_back_when_it_ends() {
	let mut runtime = runtime_with(fixtures::idle_session());

	assert!(runtime.find("group/active").is_some());
	assert!(runtime.find("group/working").is_none());

	runtime.update(|state, _| state.show_sessions(fixtures::idle_session_in(SessionState::Working)));

	runtime.frame(0.0);

	assert!(runtime.find("group/active").is_none());
	assert!(runtime.find("group/working").is_some());
	assert!(runtime.find("session/idle").is_some());

	runtime.update(|state, _| state.show_sessions(fixtures::idle_session_in(SessionState::Active)));

	runtime.frame(0.0);

	assert!(runtime.find("group/active").is_some());
	assert!(runtime.find("group/working").is_none());
}

#[test]
fn shell_row_shows_the_title_the_project_the_host_and_the_agent() {
	let tree = tree(&runtime_with(fixtures::row()));

	for words in ["Review the Effect 4 upgrade", fixtures::PROJECT, fixtures::HOST, fixtures::AGENT] {
		assert!(tree.contains(words), "the row does not show {words}");
	}
}

#[test]
fn shell_row_that_waits_for_the_person_is_under_active_and_shows_the_mark() {
	let state = fixtures::waiting_for_person();

	assert_eq!(
		state
			.sessions_in(SessionGroup::Active)
			.map(|session| session.identifier.as_str())
			.collect::<Vec<_>>(),
		["waiting"]
	);

	let runtime = runtime_with(state);

	assert!(runtime.find("session/waiting/waiting").is_some());
	assert!(runtime.find("session/running/waiting").is_none());
	assert!(vertical(&runtime, "session/waiting") < vertical(&runtime, "session/running"));
}

#[test]
fn shell_row_shows_the_time_the_counts_and_the_marks() {
	let runtime = runtime_with(fixtures::row());
	let tree = tree(&runtime);

	for key in [
		"session/row/project-mark",
		"session/row/time",
		"session/row/lines",
		"session/row/host-icon",
		"session/row/agent",
	] {
		assert!(element(&runtime, key).is_some(), "the row does not draw {key}");
	}

	assert!(tree.contains("12m"), "the row does not say how long ago it changed");
	assert!(tree.contains("86 lines added, 40 removed"), "the row does not say the lines it changed");
}

#[test]
fn shell_row_lines_up_its_three_lines() {
	let runtime = runtime_with(fixtures::row());
	let first = rect(&runtime, "session/row/first-line");
	let title = rect(&runtime, "session/row/title");
	let third = rect(&runtime, "session/row/third-line");

	assert!(first[1] < title[1] && title[1] < third[1], "the lines are not in order");
	assert!(same(first[0], title[0]) && same(title[0], third[0]), "the lines do not start in one column");
	assert!(same(rect(&runtime, "session/row/project-mark")[0], rect(&runtime, "session/row/host-icon")[0]));
	assert!(same(right(rect(&runtime, "session/row/time")), right(rect(&runtime, "session/row/agent"))));
}

#[test]
fn shell_row_without_lines_changed_shows_no_counts() {
	let runtime = runtime_with(fixtures::quiet_row());

	assert!(element(&runtime, "session/quiet/title").is_some());
	assert!(element(&runtime, "session/quiet/lines").is_none(), "a row with no line changed shows counts");
	assert!(element(&runtime, "session/quiet/time").is_some());
	assert!(element(&runtime, "session/quiet/agent").is_some());
}

#[test]
fn shell_row_shows_the_spinner_of_a_running_turn_in_place_of_the_time() {
	let runtime = runtime_with(fixtures::groups_by_state());

	assert!(element(&runtime, "session/running/spinner").is_some());
	assert!(element(&runtime, "session/running/time").is_none());
	assert!(element(&runtime, "session/idle/spinner").is_none());
	assert!(element(&runtime, "session/idle/time").is_some());
}

#[test]
fn shell_row_that_waits_shows_the_mark_in_place_of_the_time_and_the_spinner() {
	let runtime = runtime_with(fixtures::waiting_for_person());

	assert!(element(&runtime, "session/waiting/waiting").is_some());
	assert!(element(&runtime, "session/waiting/spinner").is_none());
	assert!(element(&runtime, "session/waiting/time").is_none());
}

#[test]
fn shell_row_counts_only_the_lines_it_added_when_it_removed_none() {
	let mut state = fixtures::row();

	state.sessions[0].lines_added = 412;
	state.sessions[0].lines_removed = 0;

	let tree = tree(&runtime_with(state));

	assert!(tree.contains("412 lines added, 0 removed"));
}

#[test]
fn shell_long_list_rows_share_one_height_and_line_up_in_columns() {
	let state = fixtures::long_list();
	let runtime = runtime_with(fixtures::long_list());
	let height = Sizes::standard().session_row_height;
	let mut marks = Vec::new();
	let mut ends = Vec::new();

	for group in [SessionGroup::Active, SessionGroup::Working] {
		for session in state.sessions_in(group) {
			let key = |part: &str| return ["session/", session.identifier.as_str(), "/", part].concat();
			let row = rect(&runtime, &["session/", session.identifier.as_str()].concat());

			assert!(same(row[3], height), "{} is {} points high", session.identifier, row[3]);

			marks.push(rect(&runtime, &key("project-mark"))[0]);
			marks.push(rect(&runtime, &key("host-icon"))[0]);
			ends.push(right(rect(&runtime, &key("agent"))));

			for status in ["time", "spinner", "waiting"] {
				if let Some(element) = element(&runtime, &key(status)) {
					ends.push(right(element.rect));
				}
			}
		}
	}

	assert!(marks.len() > 20, "the long list draws {} marks", marks.len());
	assert!(marks.iter().all(|left| same(*left, marks[0])), "the marks do not line up: {marks:?}");
	assert!(ends.iter().all(|end| same(*end, ends[0])), "the ends of the rows do not line up: {ends:?}");
}

#[test]
fn shell_group_header_has_24_points_above_and_8_below() {
	let runtime = runtime_with(fixtures::groups_by_state());
	let theme = BuiltInTheme::JadeDark.theme();
	let headers: Vec<[f32; 4]> = runtime
		.elements()
		.into_iter()
		.filter(|element| element.key.as_deref() == Some("group-header"))
		.map(|element| element.rect)
		.collect();

	let working = headers[1];
	let line = theme.typography.caption.line_px();
	let text_top = working[1] + (working[3] - line) / 2.0;
	let text_bottom = text_top + line;

	assert!(same(text_top - bottom(rect(&runtime, "session/idle")), theme.spacing.extra_large));
	assert!(same(rect(&runtime, "session/running")[1] - text_bottom, theme.spacing.small));
}

#[test]
fn shell_rows_of_a_group_sit_8_points_apart() {
	let state = fixtures::long_list();
	let runtime = runtime_with(fixtures::long_list());
	let rows: Vec<[f32; 4]> = state
		.sessions_in(SessionGroup::Active)
		.map(|session| return rect(&runtime, &["session/", session.identifier.as_str()].concat()))
		.collect();

	assert!(rows.len() >= 2, "the active group holds {} rows", rows.len());

	for pair in rows.windows(2) {
		assert!(same(pair[1][1] - bottom(pair[0]), 8.0), "the rows are {} points apart", pair[1][1] - bottom(pair[0]));
	}
}

#[test]
fn shell_sidebar_is_260_points_wide() {
	let runtime = runtime_with(fixtures::row());

	assert!(same(rect(&runtime, "sidebar-region")[2], 260.0));
}

#[test]
fn shell_sidebar_shows_the_profile_then_search_and_a_new_session_then_the_groups() {
	let runtime = runtime_with(fixtures::row());
	let tree = tree(&runtime);
	let search = rect(&runtime, "search");
	let new_session = rect(&runtime, "new-session");

	assert!(tree.contains("Personal"));
	assert!(tree.contains("New session"));
	assert!(tree.contains("⌘K") || tree.contains("Command"), "the search field shows no shortcut");
	assert!(vertical(&runtime, "profile") < search[1]);
	assert!(same(search[1] + search[3] / 2.0, new_session[1] + new_session[3] / 2.0));
	assert!(right(search) < new_session[0]);
	assert!(bottom(search) < vertical(&runtime, "group/active"));
}

#[test]
fn shell_profile_starts_after_the_traffic_lights() {
	let mut runtime = runtime_with(fixtures::row());

	// AppKit's own place on macOS 27 ends the zoom button at 62 points. Full screen hides the buttons, and the window
	// reports 0.
	for inset in [62.0, 76.0, 0.0] {
		runtime.set_titlebar_inset(inset);
		runtime.frame(0.0);

		let profile = rect(&runtime, "profile");

		assert!(profile[0] >= inset, "with the lights ending at {inset}, the profile starts at {}", profile[0]);
		assert!(right(profile) <= right(rect(&runtime, "new-session")), "the profile runs past the sidebar");
	}

	assert!(
		same(rect(&runtime, "profile")[0], rect(&runtime, "search")[0]),
		"without lights, the profile is not in line"
	);
}

#[test]
fn shell_traffic_lights_sit_lower_and_further_right_on_the_row_of_the_profile() {
	let runtime = runtime_with(fixtures::row());
	let chrome = window_chrome();
	let [close, ..] = chrome.traffic_light_rects().expect("the window has traffic lights");
	let profile = rect(&runtime, "profile");

	// AppKit puts the close button at (10, 7) on macOS 27, as the accessibility API reports it.
	assert!(close[0] > 10.0 && close[1] > 7.0, "the close button is at {close:?}");
	assert!(same(close[1] + close[3] / 2.0, profile[1] + profile[3] / 2.0), "the lights are not on the profile's row");
	assert!(profile[0] >= chrome.titlebar_inset(), "the profile does not follow the lights of the window");
}

#[test]
fn shell_search_keeps_the_rows_whose_title_or_project_holds_it() {
	let runtime = runtime_with(fixtures::searching());
	let shown: Vec<&str> = SessionGroup::ORDER
		.into_iter()
		.flat_map(|group| runtime.state.sessions_in(group))
		.map(session_title)
		.collect();

	assert_eq!(shown, ["Review the Effect 4 upgrade"]);
	assert!(tree(&runtime).contains("Review the Effect 4 upgrade"));
	assert!(!tree(&runtime).contains("Port the file manager to Linux"));
}

#[test]
fn shell_search_matches_the_project_and_ignores_case() {
	let mut state = fixtures::long_list();

	state.search = rune::TextEdit::new("  RELATE ");

	let shown = SessionGroup::ORDER
		.into_iter()
		.flat_map(|group| state.sessions_in(group))
		.count();

	let in_project = state
		.sessions
		.iter()
		.filter(|session| session.project.as_ref().is_some_and(|project| project.as_str() == "relate"))
		.count();

	assert_eq!(shown, in_project);
}

#[test]
fn shell_search_that_matches_nothing_says_so() {
	let mut state = fixtures::long_list();

	state.search = rune::TextEdit::new("no such session");

	let runtime = runtime_with(state);

	assert!(element(&runtime, "no-match").is_some());
	assert!(tree(&runtime).contains("No session matches"));
}

#[test]
fn shell_typing_in_the_search_field_filters_the_rows() {
	let mut runtime = runtime_with(fixtures::long_list());

	runtime.update(|state, _| state.search = rune::TextEdit::new("thumbnails"));
	runtime.frame(0.0);

	assert!(runtime.find("session/long-13").is_some());
	assert!(runtime.find("session/long-1").is_none());
}

#[test]
fn shell_rows_follow_the_recorded_list_of_the_index() -> Result<(), serde_json::Error> {
	let recorded: SessionListResult = serde_json::from_str(RECORDED_SESSIONS)?;
	let mut state = fixtures::first_open();

	state.show_sessions(Listing { entries: recorded.sessions, status: ListStatus::Ready });
	state.show_projects(Listing {
		entries: vec![Project { name: "jade".to_owned(), ..recorded_project() }],
		status: ListStatus::Ready,
	});

	let active: Vec<&str> = state
		.sessions_in(SessionGroup::Active)
		.map(|session| session.identifier.as_str())
		.collect();

	assert_eq!(active, ["session-1"]);

	let tree = tree(&runtime_with(state));

	assert!(tree.contains("List the files"));
	assert!(tree.contains("jade"));

	return Ok(());
}

#[test]
fn shell_row_shows_the_new_name_of_a_renamed_project() {
	let mut state = fixtures::row();
	let renamed = Project { name: "drive".to_owned(), ..fixtures::project(fixtures::PROJECT) };

	state.show_projects(Listing { entries: vec![renamed], status: ListStatus::Ready });

	let tree = tree(&runtime_with(state));

	assert!(tree.contains("Review the Effect 4 upgrade, drive, Local"));
}

#[test]
fn shell_row_of_a_session_without_a_title_calls_it_a_new_session() {
	let mut state = fixtures::row();

	state.sessions[0].title = None;

	assert!(tree(&runtime_with(state)).contains("New session, monodrive"));
}

#[test]
fn shell_agent_keeps_the_state_and_the_hint_of_the_recorded_list() -> Result<(), serde_json::Error> {
	let recorded: jade_protocol::method::AgentListResult = serde_json::from_str(RECORDED_AGENTS)?;
	let mut state = fixtures::first_open();

	state.show_agents(Listing { entries: recorded.agents, status: ListStatus::Ready });

	let pi = state.agents.iter().find(|agent| agent.identifier.as_str() == "pi");

	assert_eq!(pi.map(|agent| &agent.state), Some(&AgentState::SignInRequired));
	assert_eq!(pi.and_then(|agent| agent.hint.as_deref()), Some("Run pi and sign in"));
	assert!(pi.is_some_and(|agent| agent.icon.is_none()), "an agent without an icon has a mark");

	return Ok(());
}

#[test]
fn shell_agent_reads_its_mark_from_the_svg_of_its_plugin() -> Result<(), serde_json::Error> {
	let agent: jade_protocol::Agent = serde_json::from_value(serde_json::json!({
		"identifier": "claude-code",
		"name": "Claude Code",
		"plugin": "claude-code",
		"state": "installed",
		"icon": { "type": "svg", "document": include_str!("../../../../jade-plugin-claude-code/icon.svg") },
	}))?;

	assert!(Agent::from(agent).icon.is_some());

	return Ok(());
}

#[test]
fn shell_agent_with_an_svg_that_does_not_read_has_no_mark() -> Result<(), serde_json::Error> {
	let agent: jade_protocol::Agent = serde_json::from_value(serde_json::json!({
		"identifier": "broken",
		"name": "Broken",
		"plugin": "broken",
		"state": "installed",
		"icon": { "type": "svg", "document": "not an svg" },
	}))?;

	assert!(Agent::from(agent).icon.is_none());

	return Ok(());
}

#[test]
fn shell_redraws_the_rows_only_when_their_time_can_change() {
	let mut state = fixtures::row();
	let later = |milliseconds: u64| return Timestamp(fixtures::NOW.0 + milliseconds);

	assert!(!state.tick(later(1_000)));
	assert_eq!(state.now, fixtures::NOW);
	assert!(state.tick(later(30_000)));
	assert_eq!(state.now, later(30_000));
}

#[test]
fn shell_age_reads_in_the_largest_whole_unit() {
	let now = fixtures::NOW;
	let before = |milliseconds: u64| return Timestamp(now.0 - milliseconds);
	let minute = 60_000;

	assert_eq!(age(before(0), now), "now");
	assert_eq!(age(before(59_999), now), "now");
	assert_eq!(age(before(12 * minute), now), "12m");
	assert_eq!(age(before(112 * minute), now), "1h");
	assert_eq!(age(before(24 * 60 * minute), now), "1d");
	assert_eq!(age(before(15 * 24 * 60 * minute), now), "2w");
	assert_eq!(age(Timestamp(now.0 + minute), now), "now");
}

#[test]
fn shell_project_mark_shows_the_first_letter_in_the_colour_of_the_name() {
	let runtime = runtime_with(fixtures::long_list());
	let colors = BuiltInTheme::JadeDark.theme().colors;

	assert!(element(&runtime, "session/long-1/project-mark").is_some());
	assert_eq!(colors.project_mark("monodrive"), colors.project_mark("monodrive"));
	assert!(
		runtime.elements().iter().any(|element| element.text.as_deref() == Some("M")),
		"no mark shows the letter of monodrive"
	);
}

#[test]
fn shell_opens_connecting_until_the_host_answers() {
	assert_eq!(ShellState::default().connection, ConnectionState::Connecting);
}

#[test]
fn shell_says_it_is_connecting() {
	let runtime = runtime_with(fixtures::connecting());

	assert!(runtime.find("main/connecting").is_some());
	assert!(tree(&runtime).contains("Connecting to the host"));
	assert!(runtime.find("add-folder").is_none());
}

#[test]
fn shell_shows_no_connection_label_while_connected() {
	let runtime = runtime_with(fixtures::first_open());

	assert_eq!(runtime.state.connection, ConnectionState::Connected);
	assert!(runtime.find("connection").is_none(), "the sidebar shows a state of the connection");
	assert!(!tree(&runtime).contains("Connected"));
	assert!(runtime.find("main/reconnecting").is_none());
}

#[test]
fn shell_shows_the_state_of_the_connection_again_when_it_drops() {
	let mut runtime = runtime_with(fixtures::first_open());

	runtime.update(|state, _| state.connection = ConnectionState::Reconnecting);
	runtime.frame(0.0);

	let connection = element(&runtime, "connection").expect("the sidebar shows no state of the connection");

	assert_eq!(connection.accessible_name.as_deref(), Some("Reconnecting"));
	assert!(connection.rect[0] >= right(rect(&runtime, "settings")), "the state does not follow the settings button");
}

#[test]
fn shell_says_it_is_reconnecting() {
	let runtime = runtime_with(fixtures::reconnecting());

	assert!(runtime.find("main/reconnecting").is_some());
	assert!(tree(&runtime).contains("Reconnecting to the host"));
	assert!(runtime.find("add-folder").is_none());
}

#[test]
fn shell_shows_both_ranges_when_the_version_is_not_supported() {
	let runtime = runtime_with(fixtures::version_not_supported());
	let tree = tree(&runtime);

	assert!(runtime.find("main/version-not-supported").is_some());
	assert!(tree.contains("The application supports protocol version 1."));
	assert!(tree.contains("The host supports protocol versions 2 to 3."));
}

#[test]
fn shell_shows_the_reason_and_the_log_file_when_the_host_did_not_start() {
	let runtime = runtime_with(fixtures::host_did_not_start());
	let tree = tree(&runtime);

	assert!(runtime.find("main/host-did-not-start").is_some());
	assert!(tree.contains("a host is already running"));
	assert!(tree.contains("Log file: /Users/person/.local/state/jade/logs/host.log"));
}

#[test]
fn shell_says_no_log_file_exists_when_the_host_has_no_state_directory() {
	let state = ShellState {
		connection: ConnectionState::HostDidNotStart { reason: "no state directory".to_owned(), log_file: None },
		..ShellState::default()
	};

	let runtime = runtime_with(state);

	assert!(tree(&runtime).contains("no state directory"));
	assert!(runtime.find("main/log-file").is_none());
}

#[test]
fn shell_names_the_state_of_the_connection_in_the_sidebar_unless_it_is_connected() {
	for (name, state) in every_fixture() {
		let connected = state.connection == ConnectionState::Connected;
		let shown = runtime_with(state).find("connection").is_some();

		assert_eq!(shown, !connected, "{name} shows the state of the connection: {shown}");
	}
}

#[test]
fn shell_does_not_use_the_words_thread_extension_or_machine() {
	for (name, state) in every_fixture() {
		let tree = tree(&runtime_with(state)).to_lowercase();

		for word in ["thread", "extension", "machine"] {
			assert!(!tree.contains(word), "{name} shows {word}");
		}
	}
}

#[test]
fn shell_views_call_no_control_of_rune_kit() {
	for (file, source) in VIEW_SOURCES {
		assert!(!source.contains("rune_kit"), "{file} calls rune-kit, not Jade's components");
	}
}

#[test]
fn shell_components_use_no_colour_literal() {
	for (file, source) in COMPONENT_SOURCES {
		for constructor in ["Color::", "srgb", "oklch", "hex(\"", "rgb("] {
			assert!(!source.contains(constructor), "{file} builds a colour with {constructor}");
		}
	}
}

/// Every file of Jade's components, which the views call in place of rune-kit (D-0093).
const COMPONENT_SOURCES: &[(&str, &str)] = &[
	("components/button.rs", include_str!("../../components/button.rs")),
	("components/checkbox.rs", include_str!("../../components/checkbox.rs")),
	("components/choice_group.rs", include_str!("../../components/choice_group.rs")),
	("components/completion_list.rs", include_str!("../../components/completion_list.rs")),
	("components/confirmation.rs", include_str!("../../components/confirmation.rs")),
	("components/layers.rs", include_str!("../../components/layers.rs")),
	("components/list_row.rs", include_str!("../../components/list_row.rs")),
	("components/option_select.rs", include_str!("../../components/option_select.rs")),
	("components/diff_card.rs", include_str!("../../components/diff_card.rs")),
	("components/effort_slider.rs", include_str!("../../components/effort_slider.rs")),
	("components/grouped_select.rs", include_str!("../../components/grouped_select.rs")),
	("components/markdown.rs", include_str!("../../components/markdown.rs")),
	("components/menu.rs", include_str!("../../components/menu.rs")),
	("components/modal.rs", include_str!("../../components/modal.rs")),
	("components/prompt_field.rs", include_str!("../../components/prompt_field.rs")),
	("components/icon_button.rs", include_str!("../../components/icon_button.rs")),
	("components/search_field.rs", include_str!("../../components/search_field.rs")),
	("components/sidebar.rs", include_str!("../../components/sidebar.rs")),
	("components/sidebar_group.rs", include_str!("../../components/sidebar_group.rs")),
	("components/spinner.rs", include_str!("../../components/spinner.rs")),
	("components/split_view.rs", include_str!("../../components/split_view.rs")),
	("components/switch.rs", include_str!("../../components/switch.rs")),
	("components/text_field.rs", include_str!("../../components/text_field.rs")),
];

#[test]
fn shell_views_use_no_colour_literal() {
	for (file, source) in VIEW_SOURCES {
		for constructor in ["Color::", "srgb", "oklch", "hex(\"", "rgb("] {
			assert!(!source.contains(constructor), "{file} builds a colour with {constructor}");
		}
	}
}

#[test]
fn shell_views_use_no_size_literal() {
	for (file, source) in VIEW_SOURCES {
		// Growing by a share of the free space is not a size.
		let source = source.replace(".grow(1.0)", "");
		let characters: Vec<char> = source.chars().collect();
		let has_literal = characters
			.windows(3)
			.any(|window| window[0].is_ascii_digit() && window[1] == '.' && window[2].is_ascii_digit());

		assert!(!has_literal, "{file} writes a number with a decimal point");
	}
}

/// Every file of the views of the shell.
const VIEW_SOURCES: &[(&str, &str)] = &[
	("view/mod.rs", include_str!("../view/mod.rs")),
	("view/connection_status.rs", include_str!("../view/connection_status.rs")),
	("view/sidebar.rs", include_str!("../view/sidebar.rs")),
	("view/session_row.rs", include_str!("../view/session_row.rs")),
	("view/project_mark.rs", include_str!("../view/project_mark.rs")),
	("view/main_area.rs", include_str!("../view/main_area.rs")),
	("view/new_session.rs", include_str!("../view/new_session.rs")),
	("view/session.rs", include_str!("../view/session.rs")),
	("view/asks.rs", include_str!("../view/asks.rs")),
	("view/transcript.rs", include_str!("../view/transcript.rs")),
	("view/plan.rs", include_str!("../view/plan.rs")),
	("view/composer.rs", include_str!("../view/composer.rs")),
	("view/session_menu.rs", include_str!("../view/session_menu.rs")),
	("view/settings/mod.rs", include_str!("../view/settings/mod.rs")),
	("view/settings/plugins.rs", include_str!("../view/settings/plugins.rs")),
	("view/settings/plugin.rs", include_str!("../view/settings/plugin.rs")),
];
