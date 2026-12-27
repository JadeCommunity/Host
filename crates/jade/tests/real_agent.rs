//! Sends prompts to the real Claude Code through the host, with the default
//! plugin of T-0009: one whose reply streams, and one that asks for
//! permission, which one client answers while another watches (T-0012). A
//! third changes the model of a session whose agent ended (T-0061). A fourth
//! keeps the permission mode of a session across a restart of the host
//! (T-0067), a fifth asks for a plan of two steps (T-0066), and a sixth keeps
//! that plan across a restart of the host (T-0068). A seventh keeps the effort
//! of a session across a restart (T-0079), and an eighth starts a session in a
//! permission mode that it picks (T-0152). Two more send no prompt: one waits
//! for the host to list the models of Claude Code and Pi, and one starts Pi on
//! a model and a thinking level that it picks from that list (T-0078). The last
//! one of these keeps the thinking level of a session of Pi across a restart
//! (T-0154). They need Pi installed. Two others, one for each agent, work through
//! a queue of prompts and send one of them now (T-0021).
//!
//! The tests are ignored: they need Claude Code installed and signed in, and
//! they spend the tokens of the person who runs them. Each test serves the
//! sessions itself, with one project in a temporary folder, and no database of
//! projects. Run them with:
//!
//! ```sh
//! cargo gc test --package jade --test real_agent -- --ignored --nocapture
//! ```

use client::Client;
use jade::default_plugins::DEFAULT_PLUGINS;
use jade::default_plugins::RUNNER;
use jade_host::agent::AgentRuntime;
use jade_host::agent::ListingOptions;
use jade_host::agent::SessionOptions;
use jade_host::agent::Sessions;
use jade_host::agent::add_session_methods;
use jade_host::agent_status::AgentStatuses;
use jade_host::configuration::EnvironmentChanges;
use jade_host::configuration::SessionsConfiguration;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::plugin::PluginOptions;
use jade_host::session_store::DATABASE_FILE_NAME;
use jade_host::session_store::SessionStore;
use jade_host::session_store::StoredProject;
use jade_host::settings::HostSettings;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::UnixSocketListener;
use jade_host::state::StateDirectory;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentModel;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ContentBlock;
use jade_protocol::MessageRole;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::PlanEntry;
use jade_protocol::PlanEntryStatus;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectWorktrees;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::Session;
use jade_protocol::StopReason;
use jade_protocol::Timestamp;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio::time::timeout;

mod client;

/// What the test asks Claude Code. The answer takes several lines, so it
/// streams in pieces.
const PROMPT: &str = "Count from one to five in words, one word on each line, and nothing else.";

/// What the test asks Claude Code to do with a command that needs the
/// person's permission.
const COMMAND_PROMPT: &str = "Run the shell command `touch marker.txt` and say done. Keep it short.";

/// A prompt that Claude Code answers in a word.
const SHORT_PROMPT: &str = "Reply with the single word ok.";

/// A prompt whose edit Claude Code makes without asking only in the
/// permission mode `acceptEdits`.
const EDIT_PROMPT: &str = "Create the file edited.txt containing the word one. Keep it short.";

/// A task of two steps that Claude Code tracks with its task tools.
const PLAN_PROMPT: &str = "Plan a task with two steps: first write the word one, then write the word two. Track both steps with your task tools, mark each one completed. Use no other tool.";

/// A task of two steps whose first step Claude Code marks completed.
const FIRST_STEP_PROMPT: &str = "Plan a task with two steps: first write the word one, then write the word two. Track both steps with your task tools, and mark only the first one completed. Use no other tool.";

/// What the person asks after the restart: Claude Code updates the second task
/// by its number, without listing its tasks first.
const SECOND_STEP_PROMPT: &str = "mark task 2 completed";

/// A prompt whose answer streams for some seconds, so that others wait.
const LONG_PROMPT: &str =
	"Use no tool. Count from one to one hundred in words, one word on each line, and nothing else.";

/// How long the whole exchange with Claude Code may take.
const LIMIT: Duration = Duration::from_mins(5);

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_streams_a_reply() {
	timeout(LIMIT, exchange()).await.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_runs_a_command_that_one_client_allows_while_another_watches() {
	timeout(LIMIT, permission())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_changes_the_model_of_a_session_whose_agent_ended() {
	timeout(LIMIT, model_change())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_keeps_the_permission_mode_of_a_session_across_a_restart() {
	timeout(LIMIT, permission_mode_after_restart())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_runs_the_first_turn_in_the_picked_mode() {
	timeout(LIMIT, first_turn_in_a_picked_mode())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_reports_a_plan() {
	timeout(LIMIT, plan()).await.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_keeps_its_plan_across_a_restart() {
	timeout(LIMIT, plan_after_restart())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_keeps_the_effort_of_a_session_across_a_restart() {
	timeout(LIMIT, effort_after_restart())
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code and Pi as the person set them up"]
async fn real_agent_lists_the_models_of_both_agents() {
	timeout(LIMIT, models_of_both_agents())
		.await
		.expect("the agents listed their models within the limit");
}

#[tokio::test]
#[ignore = "runs Pi as the person set it up"]
async fn real_agent_pi_starts_with_a_picked_model() {
	timeout(LIMIT, pi_on_a_picked_model())
		.await
		.expect("Pi started within the limit");
}

#[tokio::test]
#[ignore = "runs Pi, with the tokens of the person who runs it"]
async fn real_agent_pi_keeps_the_thinking_level_of_a_session_across_a_restart() {
	timeout(LIMIT, thinking_level_after_restart())
		.await
		.expect("Pi answered within the limit");
}

#[tokio::test]
#[ignore = "runs Claude Code, signed in, with the tokens of the person who runs it"]
async fn real_agent_claude_code_works_through_a_queue() {
	timeout(LIMIT, queue("claude-code"))
		.await
		.expect("Claude Code answered within the limit");
}

#[tokio::test]
#[ignore = "runs Pi, with the tokens of the person who runs it"]
async fn real_agent_pi_works_through_a_queue() {
	timeout(LIMIT, queue("pi")).await.expect("Pi answered within the limit");
}

/// Prompts wait while the agent counts, and run in their order. Then the person
/// sends the last one of two now, which cuts the counting short. Every answer
/// follows its own prompt, so nothing of a turn reaches the next one.
async fn queue(agent: &str) {
	let host = Host::start().await;
	let models = host.models(agent).await;
	let small = models
		.iter()
		.find(|model| return model.value.contains("haiku"))
		.expect("the agent has a small model");

	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create_with(agent, json!({ "model": { "model": small.value } })).await;

	let word = |word: &str| return format!("Reply with the single word {word}.");

	client.prompt(&session, LONG_PROMPT).await;
	client.prompt(&session, &word("blue")).await;
	client.prompt(&session, &word("green")).await;

	let finished = Some(StopReason::TurnEnded);
	let ends = [client.end_of_turn().await, client.end_of_turn().await, client.end_of_turn().await];

	client.prompt(&session, LONG_PROMPT).await;
	client.prompt(&session, &word("red")).await;

	let last = json!({ "session": session.identifier, "prompt": [{ "type": "text", "text": word("yellow") }] });
	let last = client.call("session/prompt", last).await;

	// The answer streams, so the cancel meets an agent that works.
	client.answer_begins().await;

	let last = json!({ "session": session.identifier, "message": last["message"] });
	client.call("queue/send_now", last).await;

	let later_ends = [client.end_of_turn().await, client.end_of_turn().await, client.end_of_turn().await];
	let turns = client.answers(&session).await;

	host.stop().await;

	assert_eq!(ends, [finished.clone(), finished.clone(), finished.clone()]);
	assert_eq!(later_ends, [Some(StopReason::Cancelled), finished.clone(), finished]);

	let [counted, blue, green, cut, yellow, red] = turns.as_slice() else {
		panic!("six prompts ran: {turns:?}");
	};

	assert!(
		counted.contains("ninety") && !cut.contains("ninety"),
		"the first count ended, the second did not: {turns:?}"
	);

	for (answer, word) in [(blue, "blue"), (green, "green"), (yellow, "yellow"), (red, "red")] {
		assert!(answer.contains(word) && answer.len() < 20, "{word} has its own answer: {turns:?}");
	}
}

/// The host lists the models of both agents after it detects them, each with
/// the values that a session's options take, and with the effort that the
/// agent gives it when the person picks none (T-0088).
async fn models_of_both_agents() {
	let host = Host::start().await;

	let claude_code = host.models("claude-code").await;
	let pi = host.models("pi").await;

	host.stop().await;

	let values: Vec<&str> = claude_code.iter().map(|model| return model.value.as_str()).collect();

	assert!(values.contains(&"default") && values.contains(&"haiku"), "the models of Claude Code: {values:?}");
	assert!(
		claude_code.iter().all(|model| return !model.efforts.is_empty()),
		"every model of Claude Code has efforts: {claude_code:?}"
	);

	// Claude Code applies an effort to every model, its own when the person set none.
	let offers_its_default = |model: &AgentModel| {
		return model
			.default_effort
			.as_ref()
			.is_some_and(|default| return model.efforts.iter().any(|effort| return effort.value == *default));
	};

	assert!(
		claude_code.iter().all(offers_its_default),
		"every model of Claude Code starts on one of its efforts: {claude_code:?}"
	);

	assert!(pi.iter().all(|model| return model.value.contains('/')), "each value of Pi names its provider: {pi:?}");

	// Pi starts on the person's default thinking level, which the models that reason offer.
	assert!(pi.iter().any(offers_its_default), "a model of Pi starts on one of its efforts: {pi:?}");
}

/// The person picks a model of Pi with the thinking level `low`. Pi starts on
/// them, and the new session shows both as its options, with no prompt sent.
async fn pi_on_a_picked_model() {
	let host = Host::start().await;
	let picked = model_that_thinks_at_low(&host).await;

	let mut client = Client::connect(&host.socket, "A").await;
	let model = json!({ "model": picked, "effort": "low" });
	let session = client.create_with("pi", json!({ "model": model })).await;

	let (current, level) = loop {
		let update = client.next_update().await;

		if let (Some(current), Some(level)) =
			(current_value_of(&update, "model"), current_value_of(&update, "thinkingLevel"))
		{
			break (current, level);
		}
	};

	client.call("session/close", json!({ "session": session.identifier })).await;
	host.stop().await;

	assert_eq!(current, picked);
	assert_eq!(level, "low");
}

/// The person starts Pi on the thinking level `low`, and the host restarts
/// after a first turn. The session shows `low` when the next turn starts to
/// answer, and still at its end. The test says something only when the
/// person's default level is another one.
async fn thinking_level_after_restart() {
	let host = Host::start().await;
	let model = json!({ "model": model_that_thinks_at_low(&host).await, "effort": "low" });

	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create_with("pi", json!({ "model": model })).await;

	client.prompt(&session, SHORT_PROMPT).await;
	assert_eq!(client.end_of_turn().await, Some(StopReason::TurnEnded));

	drop(client);
	let host = host.restart().await;

	let mut client = Client::connect(&host.socket, "A").await;
	client.watch(&session).await;
	client.prompt(&session, SHORT_PROMPT).await;

	let mut shown = Vec::new();
	let mut answered_on = None;

	let stop_reason = loop {
		match client.next_update().await {
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			Update::SessionMessageChunk(_) if answered_on.is_none() => answered_on = shown.last().cloned(),
			update => shown.extend(current_value_of(&update, "thinkingLevel")),
		}
	};

	host.stop().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(answered_on.as_deref(), Some("low"), "the levels after the restart: {shown:?}");
	assert_eq!(shown.last().map(String::as_str), Some("low"), "the levels after the restart: {shown:?}");
}

/// A model of Pi that offers the thinking level `low`, a cheap one when Pi has
/// it.
async fn model_that_thinks_at_low(host: &Host) -> String {
	let models = host.models("pi").await;
	let offers_low = |model: &&AgentModel| return model.efforts.iter().any(|effort| return effort.value == "low");

	return models
		.iter()
		.filter(offers_low)
		.find(|model| return model.value.contains("haiku"))
		.or_else(|| return models.iter().find(offers_low))
		.expect("Pi offers a model that thinks at low")
		.value
		.clone();
}

async fn exchange() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	let prompt = json!({ "session": session.identifier, "prompt": [{ "type": "text", "text": PROMPT }] });
	client.call("session/prompt", prompt).await;

	let mut log = Vec::new();
	let mut reply = Vec::new();

	let stop_reason = loop {
		let update = client.next_update().await;

		log.push(update.tag().to_owned());

		match update {
			Update::SessionMessage(message) if message.role == MessageRole::Assistant => {
				reply.push(text(message.content.as_deref().unwrap_or_default()));
			}
			Update::SessionMessageChunk(chunk) if chunk.role == MessageRole::Assistant => {
				reply.push(text(std::slice::from_ref(&chunk.content)));
			}
			Update::SessionDetails(details) if details.error.is_some() => log.push(format!("{:?}", details.error)),
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			_ => {}
		}
	};

	host.stop().await;

	let whole = reply.concat().to_lowercase();

	assert!(reply.len() > 1, "the reply came in one update or none: {reply:?}, after {log:?}");
	assert!(whole.contains("five"), "the reply does not count to five: {reply:?}");
	assert_eq!(stop_reason, Some(StopReason::TurnEnded), "{log:?}");
}

/// Claude Code offers its task tools only when the host passes it the
/// variables of the driver, so a plan proves that the process got them.
async fn plan() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	client.prompt(&session, PLAN_PROMPT).await;

	let (stop_reason, entries) = client.plan_of_turn().await;

	host.stop().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(entries.len(), 2, "the last plan of the session: {entries:?}");
}

/// Claude Code makes a plan of two tasks and completes the first one. The host
/// restarts, and Claude Code marks the second task completed by its number,
/// which the driver applies to the plan that the session showed.
async fn plan_after_restart() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	client.prompt(&session, FIRST_STEP_PROMPT).await;

	let (stop_reason, before) = client.plan_of_turn().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(statuses(&before), [PlanEntryStatus::Completed, PlanEntryStatus::Pending], "{before:?}");

	drop(client);
	let host = host.restart().await;

	let mut client = Client::connect(&host.socket, "A").await;
	client.watch(&session).await;
	client.prompt(&session, SECOND_STEP_PROMPT).await;

	let (stop_reason, after) = client.plan_of_turn().await;

	host.stop().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(statuses(&after), [PlanEntryStatus::Completed, PlanEntryStatus::Completed], "{after:?}");
}

fn statuses(entries: &[PlanEntry]) -> Vec<PlanEntryStatus> {
	return entries.iter().map(|entry| return entry.status.clone()).collect();
}

/// Claude Code asks before it runs a command. Client A allows it, client B
/// learns that A answered, and the command runs.
async fn permission() {
	let host = Host::start().await;
	let mut first = Client::connect(&host.socket, "A").await;
	let mut second = Client::connect(&host.socket, "B").await;
	let session = first.create().await;

	second.subscribe(&session).await;

	let prompt = json!({ "session": session.identifier, "prompt": [{ "type": "text", "text": COMMAND_PROMPT }] });
	first.call("session/prompt", prompt).await;

	let asked = first.permission_request(&PermissionRequestStatus::Pending).await;
	let allow = asked
		.options
		.iter()
		.find(|option| return option.kind == PermissionOptionKind::AllowOnce)
		.expect("the request offers to allow the command once");

	let answer = json!({ "session": session.identifier, "request": asked.request, "option": allow.identifier });
	first.call("permission/answer", answer).await;

	let answered = second.permission_request(&PermissionRequestStatus::Answered).await;
	let stop_reason = second.end_of_turn().await;
	let marker = host.directory.path().join("project/marker.txt").exists();

	host.stop().await;

	assert_eq!(answered.answered_by.and_then(|answerer| return answerer.name).as_deref(), Some("A"));
	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert!(marker, "the command that A allowed ran");
}

/// Claude Code names its session in a first turn, and its agent ends. A change
/// of model starts it again, resuming that session, and the session keeps the
/// new model through the next turn, whose `init` frame names the model that
/// Claude Code runs.
async fn model_change() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	let (current, choices) = loop {
		if let Some(model) = model_of(&client.next_update().await) {
			break model;
		}
	};

	let picked = choices
		.iter()
		.find(|choice| return *choice != &current && choice.contains("haiku"))
		.or_else(|| return choices.iter().find(|choice| return *choice != &current))
		.expect("Claude Code offers another model")
		.clone();

	client.prompt(&session, SHORT_PROMPT).await;
	assert_eq!(client.end_of_turn().await, Some(StopReason::TurnEnded));

	client.call("session/close", json!({ "session": session.identifier })).await;

	let change = json!({
		"session": session.identifier,
		"option": "model",
		"value": { "type": "select", "value": picked },
	});

	client.call("session/set_config_option", change).await;

	let mut shown = Vec::new();

	while shown.last() != Some(&picked) {
		if let Some((model, _)) = model_of(&client.next_update().await) {
			shown.push(model);
		}
	}

	client.prompt(&session, SHORT_PROMPT).await;

	let stop_reason = loop {
		match client.next_update().await {
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			update => {
				if let Some((model, _)) = model_of(&update) {
					shown.push(model);
				}
			}
		}
	};

	host.stop().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(shown.last(), Some(&picked), "the models that the session showed after the change: {shown:?}");
}

/// The person picks "Accept edits", and Claude Code names its session in a
/// first turn. The host restarts, and the next prompt asks for an edit, which
/// Claude Code makes without a permission request only in that mode.
async fn permission_mode_after_restart() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	while current_value_of(&client.next_update().await, "permissionMode").is_none() {}

	let change = json!({
		"session": session.identifier,
		"option": "permissionMode",
		"value": { "type": "select", "value": "acceptEdits" },
	});

	client.call("session/set_config_option", change).await;

	while current_value_of(&client.next_update().await, "permissionMode").as_deref() != Some("acceptEdits") {}

	client.prompt(&session, SHORT_PROMPT).await;
	assert_eq!(client.end_of_turn().await, Some(StopReason::TurnEnded));

	drop(client);
	let host = host.restart().await;

	let mut client = Client::connect(&host.socket, "A").await;
	client.watch(&session).await;
	client.prompt(&session, EDIT_PROMPT).await;

	let mut shown = Vec::new();
	let mut asked = false;

	let stop_reason = loop {
		match client.next_update().await {
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			Update::SessionPermissionRequest(_) => {
				asked = true;

				break None;
			}
			update => shown.extend(current_value_of(&update, "permissionMode")),
		}
	};

	let edited = host.directory.path().join("project/edited.txt").exists();

	host.stop().await;

	assert!(!asked, "Claude Code asked before the edit, after the modes {shown:?}");
	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert!(edited, "Claude Code made the edit");
	assert_eq!(shown.last().map(String::as_str), Some("acceptEdits"), "the modes after the restart: {shown:?}");
}

/// The person starts a session in "Accept edits" and sends the prompt at once,
/// before Claude Code reported its options. It makes the edit without a
/// permission request only in that mode.
async fn first_turn_in_a_picked_mode() {
	let host = Host::start().await;
	host.models("claude-code").await;

	let mut client = Client::connect(&host.socket, "A").await;
	let picks = json!({ "model": { "model": "haiku", "effort": "low" }, "mode": "acceptEdits" });
	let session = client.create_with("claude-code", picks).await;

	client.prompt(&session, EDIT_PROMPT).await;

	let mut shown = Vec::new();
	let mut asked = false;

	let stop_reason = loop {
		match client.next_update().await {
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			Update::SessionPermissionRequest(_) => {
				asked = true;

				break None;
			}
			update => shown.extend(current_value_of(&update, "permissionMode")),
		}
	};

	let edited = host.directory.path().join("project/edited.txt").exists();

	host.stop().await;

	assert!(!asked, "Claude Code asked before the edit, after the modes {shown:?}");
	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert!(edited, "Claude Code made the edit");
	assert_eq!(shown.first().map(String::as_str), Some("acceptEdits"), "the first mode that shows: {shown:?}");
}

/// The session shows the effort that Claude Code applies, and the person picks
/// `low`. Claude Code names its session in a first turn, the host restarts,
/// and the session that resumes shows `low` again once Claude Code applied it.
async fn effort_after_restart() {
	let host = Host::start().await;
	let mut client = Client::connect(&host.socket, "A").await;
	let session = client.create().await;

	while current_value_of(&client.next_update().await, "effort").is_none() {}

	let change = json!({
		"session": session.identifier,
		"option": "effort",
		"value": { "type": "select", "value": "low" },
	});

	client.call("session/set_config_option", change).await;

	while current_value_of(&client.next_update().await, "effort").as_deref() != Some("low") {}

	client.prompt(&session, SHORT_PROMPT).await;
	assert_eq!(client.end_of_turn().await, Some(StopReason::TurnEnded));

	drop(client);
	let host = host.restart().await;

	let mut client = Client::connect(&host.socket, "A").await;
	client.watch(&session).await;
	client.prompt(&session, SHORT_PROMPT).await;

	let mut shown = Vec::new();

	let stop_reason = loop {
		match client.next_update().await {
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => break turn.stop_reason,
			update => shown.extend(current_value_of(&update, "effort")),
		}
	};

	host.stop().await;

	assert_eq!(stop_reason, Some(StopReason::TurnEnded));
	assert_eq!(shown.last().map(String::as_str), Some("low"), "the efforts after the restart: {shown:?}");
}

/// The current value of the select option `option`, when `update` gives the
/// options.
fn current_value_of(update: &Update, option: &str) -> Option<String> {
	let Update::SessionConfigurationOptions(options) = update else {
		return None;
	};

	return options
		.configuration_options
		.iter()
		.filter(|candidate| return candidate.identifier.as_str() == option)
		.find_map(|option| {
			return match &option.control {
				ConfigurationOptionControl::Select(select) => Some(select.current_value.clone()),
				_ => None,
			};
		});
}

/// The current model and the models offered, when `update` gives the options.
fn model_of(update: &Update) -> Option<(String, Vec<String>)> {
	let Update::SessionConfigurationOptions(options) = update else {
		return None;
	};

	return options
		.configuration_options
		.iter()
		.filter(|option| return option.identifier.as_str() == "model")
		.find_map(|option| {
			let ConfigurationOptionControl::Select(select) = &option.control else {
				return None;
			};

			let choices = select.choices.iter().map(|choice| return choice.value.clone()).collect();

			return Some((select.current_value.clone(), choices));
		});
}

/// A host that serves the sessions of the default plugins on a socket in a
/// temporary folder, with the project `real` in it.
struct Host {
	directory: TempDir,
	statuses: AgentStatuses,
	sessions: Sessions,
	socket: PathBuf,
	serving: JoinHandle<std::io::Result<()>>,
}

impl Host {
	async fn start() -> Self {
		let directory = tempfile::Builder::new()
			.prefix("jr")
			.tempdir_in("/tmp")
			.expect("a temporary folder");

		std::fs::create_dir(directory.path().join("project")).expect("the project folder");

		return Self::serve(directory).await;
	}

	/// Stops the host as `jade serve` does when a signal ends it, and starts
	/// another one on the same folder.
	async fn restart(self) -> Self {
		self.sessions.shutdown().await;
		self.serving.abort();
		let _ = self.serving.await;

		return Self::serve(self.directory).await;
	}

	/// Serves the sessions of `directory`, whose folder `project` is the
	/// project `real`.
	async fn serve(directory: TempDir) -> Self {
		let project = directory.path().join("project");
		let environment = HostEnvironment::capture(&CaptureOptions::default(), &EnvironmentChanges::default());
		let plugins = PluginHost::load_with_defaults(
			DEFAULT_PLUGINS,
			None,
			PluginOptions::new(PluginLimits::default(), environment.clone())
				.with_runner(RUNNER)
				.with_agent_files(directory.path().join("agent-files")),
		)
		.expect("the default plugins load");

		let state = StateDirectory::open(directory.path().join("state")).expect("the state directory");
		let store = SessionStore::open(&state.data().join(DATABASE_FILE_NAME)).expect("the store");

		let identifier = ProjectIdentifier::new("real");

		// The host that restarts finds the project in the database.
		if store.project(&identifier).expect("the store reads").is_none() {
			let project = StoredProject {
				identifier,
				name: "real".to_owned(),
				folder: project,
				created_at: Timestamp(1),
				icon: None,
				color: None,
				worktrees: ProjectWorktrees::default(),
			};

			store.insert_project(&project).expect("the project is added");
		}

		let plugins = Arc::new(plugins);
		let environment = Arc::new(environment);
		let listing = ListingOptions::new(state.listing());
		let statuses = AgentStatuses::detect(Arc::clone(&plugins), Arc::clone(&environment), listing).await;

		let sessions = Sessions::new(
			AgentRuntime { plugins, environment, statuses: statuses.clone(), access: None },
			state.session_folders().expect("the folder of the data"),
			SessionOptions::default(),
			HostSettings::new(&SessionsConfiguration::default(), &BTreeMap::new()),
			Arc::new(store),
		)
		.expect("the sessions load");

		let listener = UnixSocketListener::bind_in(&state).expect("the socket");
		let socket = listener.path().to_path_buf();
		let server = Server::new(add_session_methods(Router::new(), &sessions));
		let serving = tokio::spawn(async move { server.serve(listener).await });

		return Self { directory, statuses, sessions, socket, serving };
	}

	/// The models of `agent`, once the host has listed them.
	async fn models(&self, agent: &str) -> Vec<AgentModel> {
		let agent = AgentIdentifier::new(agent);

		loop {
			let models = self.statuses.models(&agent);

			if !models.is_empty() {
				return models;
			}

			tokio::time::sleep(Duration::from_millis(200)).await;
		}
	}

	async fn stop(self) {
		self.sessions.shutdown().await;
		self.serving.abort();
	}
}

impl Client {
	/// Creates a session of Claude Code in the project `real`, and subscribes
	/// to it.
	async fn create(&mut self) -> Session {
		return self.create_with("claude-code", json!({})).await;
	}

	/// Creates a session of `agent` in the project `real`, with the members of
	/// `picks`, such as the model and the mode, and subscribes to it.
	async fn create_with(&mut self, agent: &str, picks: Value) -> Session {
		let mut parameters = picks;
		parameters["project"] = json!("real");
		parameters["agent"] = json!(agent);

		let result = self.call("session/create", parameters).await;
		let session: Session = serde_json::from_value(result).expect("the session decodes");
		self.subscribe(&session).await;

		return session;
	}

	/// Subscribes to the topic of `session` from its first update.
	async fn subscribe(&mut self, session: &Session) {
		let topic = json!({ "topic": format!("session/{}", session.identifier), "lastSequence": 0 });

		self.call(SUBSCRIBE_METHOD, topic).await;
	}

	/// Subscribes to the topic of `session` from a snapshot of it, so that
	/// only the updates after it follow.
	async fn watch(&mut self, session: &Session) {
		let topic = json!({ "topic": format!("session/{}", session.identifier) });

		self.call(SUBSCRIBE_METHOD, topic).await;
	}

	/// Sends a prompt with one text block.
	async fn prompt(&mut self, session: &Session, text: &str) {
		let prompt = json!({ "session": session.identifier, "prompt": [{ "type": "text", "text": text }] });

		self.call("session/prompt", prompt).await;
	}

	/// Reads updates until the permission request has `status`.
	async fn permission_request(&mut self, status: &PermissionRequestStatus) -> PermissionRequestUpdate {
		loop {
			if let Update::SessionPermissionRequest(request) = self.next_update().await
				&& request.status == *status
			{
				return request;
			}
		}
	}

	/// Reads updates until the turn ends, and returns its stop reason and the
	/// last plan that the turn showed, which has no entries when it showed none.
	async fn plan_of_turn(&mut self) -> (Option<StopReason>, Vec<PlanEntry>) {
		let mut entries = Vec::new();

		loop {
			match self.next_update().await {
				Update::SessionPlan(plan) => entries = plan.entries,
				Update::SessionTurn(turn) if turn.state == TurnState::Idle => return (turn.stop_reason, entries),
				_ => {}
			}
		}
	}

	/// Reads updates until the agent thinks or answers.
	async fn answer_begins(&mut self) {
		loop {
			if matches!(self.next_update().await, Update::SessionMessageChunk(_)) {
				return;
			}
		}
	}

	/// What the agent answered to each prompt of the transcript, in lower case.
	async fn answers(&mut self, session: &Session) -> Vec<String> {
		self.watch(session).await;

		let snapshot = loop {
			if let Update::SessionSnapshot(snapshot) = self.next_update().await {
				break snapshot;
			}
		};

		let mut answers: Vec<String> = Vec::new();

		for entry in &snapshot.transcript {
			let TranscriptEntry::Message(message) = entry else {
				continue;
			};

			if message.role == MessageRole::User {
				answers.push(String::new());

				continue;
			}

			let texts = message
				.content
				.iter()
				.filter(|block| return matches!(block, ContentBlock::Text(_)))
				.cloned()
				.collect::<Vec<_>>();

			if let Some(answer) = answers.last_mut() {
				answer.push_str(&text(&texts).to_lowercase());
			}
		}

		return answers;
	}

	/// Reads updates until the turn ends, and returns its stop reason.
	async fn end_of_turn(&mut self) -> Option<StopReason> {
		loop {
			if let Update::SessionTurn(turn) = self.next_update().await
				&& turn.state == TurnState::Idle
			{
				return turn.stop_reason;
			}
		}
	}
}

fn text(content: &[ContentBlock]) -> String {
	return content
		.iter()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) => Some(text.text.as_str()),
				ContentBlock::Thinking(thought) => Some(thought.text.as_str()),
				ContentBlock::Image(_) | ContentBlock::Unknown(_) => None,
			};
		})
		.collect();
}
