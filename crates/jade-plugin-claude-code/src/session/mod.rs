//! One session of Claude Code: what the driver remembers between lines, and
//! how a frame of Claude Code or a command of the person changes it.
//!
//! The driver does no I/O. Each call returns the actions that the host carries
//! out: updates for clients, frames for Claude Code's standard input, and the
//! end of the turn.

use crate::action::Action;
use crate::action::Launch;
use crate::command::Command;
use crate::configuration::Configuration;
use crate::frame::Frame;
use crate::plan::Plan;
use crate::request;
use jade_protocol::ContentBlock;
use jade_protocol::ModelChoice;
use jade_protocol::PlanEntry;
use jade_protocol::SessionIdentifier;
use jade_protocol::ToolCallIdentifier;
use jade_protocol::ToolCallStatus;
use jade_protocol::ToolCallUpdate;
use jade_protocol::Update;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

mod assistant;
mod command;
mod control;
mod result;
mod system;

/// The arguments that make Claude Code speak stream-json on its standard
/// streams, stream the pieces of a message, and ask the client about every
/// tool that needs permission.
const ARGUMENTS: [&str; 9] = [
	"--print",
	"--output-format",
	"stream-json",
	"--input-format",
	"stream-json",
	"--verbose",
	"--include-partial-messages",
	"--permission-prompt-tool",
	"stdio",
];

/// The variables that turn on the tools through which Claude Code keeps its
/// plan. With `--print`, Claude Code offers `TaskCreate` and `TaskUpdate` only
/// when this variable is set. `--tools` would turn them on too, but it lists
/// every tool that Claude Code may use, and it would replace a list that the
/// person gives.
const ENVIRONMENT: [(&str, &str); 1] = [("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")];

/// The model that Claude Code starts on without `--model`.
const DEFAULT_MODEL: &str = "default";

/// The identifier of the `get_settings` request that a session sends at its
/// start. It stays out of the numbered requests, so that the numbers of the
/// requests after it do not depend on whether the session asked.
pub const SETTINGS_REQUEST: &str = "jade-settings";

/// A tool call that has no result yet.
struct PendingTool {
	name: String,
	input: Value,
}

/// A permission request that waits for the person.
struct PendingPermission {
	input: Value,
	tool_use_identifier: Option<String>,
}

/// The questions of one `AskUserQuestion` call, which the person answers one
/// by one.
struct PendingQuestions {
	input: Value,
	texts: Vec<String>,
	options: Vec<Vec<String>>,
	answers: BTreeMap<usize, String>,
}

/// The state of one session.
pub struct Session {
	identifier: SessionIdentifier,
	agent_identifier: Option<String>,
	initialize_request: String,
	request_count: u32,

	/// Whether the person sent a prompt that no `result` frame closed yet.
	turn_running: bool,

	/// Whether the `result` of a cancelled turn is still to come. Claude Code
	/// goes on printing frames of that turn until then, and the driver drops
	/// them, because the turn has ended already.
	discarding: bool,

	/// The message that is streaming.
	current_message: Option<String>,

	/// The text and thinking of each message of the turn, which an update
	/// replaces whole.
	messages: BTreeMap<String, Vec<ContentBlock>>,

	tools: BTreeMap<String, PendingTool>,
	refused: BTreeSet<String>,
	permissions: BTreeMap<String, PendingPermission>,
	questions: BTreeMap<String, PendingQuestions>,
	plan: Plan,
	configuration: Configuration,

	/// The configuration changes that Claude Code did not answer yet, by the
	/// identifier of the request: the option and the value.
	pending_changes: BTreeMap<String, (String, String)>,

	/// The tokens that the context held after the last request to the model.
	context_tokens: Option<u64>,
}

impl Session {
	/// A session that did not start yet. `identifier` is Jade's identifier of it.
	pub fn new(identifier: &str) -> Self {
		return Self {
			identifier: SessionIdentifier::new(identifier),
			agent_identifier: None,
			initialize_request: String::new(),
			request_count: 0,
			turn_running: false,
			discarding: false,
			current_message: None,
			messages: BTreeMap::new(),
			tools: BTreeMap::new(),
			refused: BTreeSet::new(),
			permissions: BTreeMap::new(),
			questions: BTreeMap::new(),
			plan: Plan::default(),
			configuration: Configuration::default(),
			pending_changes: BTreeMap::new(),
			context_tokens: None,
		};
	}

	/// Starts the session, or resumes it when `agent_session` is the identifier
	/// that Claude Code gave it. `plan` holds the entries of the plan that the
	/// session showed last, which Claude Code's later changes of its tasks
	/// apply to. The driver does not show them again, since the host already
	/// does. A new session starts on `model`, the one that the person picked,
	/// with its effort, and in the permission mode `mode`.
	///
	/// The mode is an argument and not a request, so it holds before Claude Code
	/// reads the first prompt. A version that does not have the mode refuses to
	/// start, and the session shows why. It would answer a request with an error
	/// and run the prompt in another mode.
	pub fn start(
		&mut self,
		agent_session: Option<&str>,
		plan: Vec<PlanEntry>,
		model: Option<&ModelChoice>,
		mode: Option<&str>,
	) -> Launch {
		self.agent_identifier = agent_session.map(str::to_owned);
		self.plan = Plan::restore(plan);

		let mut arguments: Vec<String> = ARGUMENTS.iter().map(|argument| return (*argument).to_owned()).collect();

		if let Some(agent_session) = agent_session {
			arguments.extend(["--resume".to_owned(), agent_session.to_owned()]);
		}

		if let Some(choice) = model {
			self.configuration.start_on(choice);

			if choice.model != DEFAULT_MODEL {
				arguments.extend(["--model".to_owned(), choice.model.clone()]);
			}

			if let Some(effort) = &choice.effort {
				arguments.extend(["--effort".to_owned(), effort.clone()]);
			}
		}

		// The default mode goes too, since the person's settings can name another one.
		if let Some(mode) = mode {
			arguments.extend(["--permission-mode".to_owned(), mode.to_owned()]);
		}

		let environment = ENVIRONMENT
			.iter()
			.map(|(name, value)| return ((*name).to_owned(), (*value).to_owned()))
			.collect();

		self.initialize_request = self.next_request();

		let mut actions = vec![Action::Write(request::initialize(&self.initialize_request))];

		// The effort comes from `--effort`, or else from the settings that Claude Code applies.
		if !self.configuration.knows_effort() {
			actions.push(Action::Write(request::get_settings(SETTINGS_REQUEST)));
		}

		return Launch { arguments, environment, actions };
	}

	/// Translates a line of Claude Code's standard output, without the line
	/// feed. A line that is not JSON, and a frame of a kind that the driver
	/// does not know, give no action.
	pub fn on_output(&mut self, line: &str) -> Vec<Action> {
		let Some(frame) = Frame::parse(line) else {
			return Vec::new();
		};

		if self.discarding {
			return match frame {
				Frame::Result(_) => {
					self.discarding = false;

					Vec::new()
				}
				Frame::ControlResponse(frame) => self.on_control_response(frame),
				_ => Vec::new(),
			};
		}

		return match frame {
			Frame::System(frame) => self.on_system(&frame),
			Frame::Assistant(frame) => self.on_assistant(frame),
			Frame::User(frame) => self.on_user(&frame),
			Frame::StreamEvent(frame) => self.on_stream_event(frame),
			Frame::Result(frame) => self.on_result(&frame),
			Frame::ControlRequest(frame) => self.on_control_request(frame),
			Frame::ControlResponse(frame) => self.on_control_response(frame),
			Frame::Unknown => Vec::new(),
		};
	}

	/// Translates a command of the person.
	pub fn on_command(&mut self, command: Command) -> Vec<Action> {
		return match command {
			Command::Prompt(prompt) => self.prompt(&prompt),
			Command::Cancel => self.cancel(),
			Command::AnswerPermission { request, option } => self.answer_permission(&request, &option),
			Command::AnswerQuestion { question, answer } => self.answer_question(&question, &answer),
			Command::ChangeConfiguration { option, value } => self.change_configuration(&option, &value),
		};
	}

	/// Tells the driver that the process ended. A turn that was running ends
	/// with the reason that the agent ended.
	pub fn on_exit(&mut self) -> Vec<Action> {
		let running = self.turn_running;
		let mut actions = self.close_turn();

		if running {
			actions.push(Action::EndTurn(Some(jade_protocol::StopReason::AgentExited)));
		}

		return actions;
	}

	/// The identifier for the next request that the driver writes. Claude Code
	/// repeats it in its answer.
	fn next_request(&mut self) -> String {
		self.request_count += 1;

		return format!("jade-{}", self.request_count);
	}

	/// An update of the status of a tool call.
	fn tool_call_status(&self, tool_use_identifier: &str, status: ToolCallStatus) -> Action {
		return Action::Emit(Update::SessionToolCall(ToolCallUpdate {
			session: self.identifier.clone(),
			tool_call: ToolCallIdentifier::new(tool_use_identifier),
			title: None,
			category: None,
			status: Some(status),
			content: None,
			locations: None,
		}));
	}

	/// The turn ends: what it left open is closed. Each shown tool call without
	/// a result ends as cancelled: one that waits for permission, because the
	/// host cancels the permission requests and the questions that nobody
	/// answered, and one that runs, because the cancel or the end of the
	/// process stops it. The actions are those updates, which come before the
	/// end of the turn.
	fn close_turn(&mut self) -> Vec<Action> {
		let actions = self
			.tools
			.keys()
			.map(|identifier| return self.tool_call_status(identifier, ToolCallStatus::Cancelled))
			.collect();

		self.turn_running = false;
		self.current_message = None;
		self.messages.clear();
		self.tools.clear();
		self.refused.clear();
		self.permissions.clear();
		self.questions.clear();

		return actions;
	}
}
