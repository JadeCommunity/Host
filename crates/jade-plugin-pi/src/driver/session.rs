use super::action::Action;
use super::configuration::Configuration;
use super::dialog::Dialog;
use super::tool::ToolCallRecord;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::TextContent;
use jade_protocol::Update;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::VecDeque;

/// The command that changes the model.
const SET_MODEL: &str = "set_model";

/// The command that sends a prompt.
const PROMPT: &str = "prompt";

/// What the driver keeps for one session while Pi's process runs.
pub struct Session {
	pub(super) identifier: SessionIdentifier,

	/// Tells this process from earlier ones of the same session, so that the
	/// identifiers of messages that the driver makes do not repeat.
	run: u64,

	next_command: u32,
	next_error: u32,

	/// Whether Pi has not answered the last `set_model` yet.
	changing_model: bool,

	/// The commands that wait for that answer, in the order that Pi gets them.
	held: VecDeque<HeldCommand>,

	/// Whether a turn runs, as far as the driver knows. The host starts a turn
	/// when it sends a prompt, and the driver ends it.
	pub(super) running: bool,

	/// The assistant message that streams now.
	pub(super) assistant: Option<MessageIdentifier>,

	pub(super) tool_calls: BTreeMap<String, ToolCallRecord>,

	/// The error of the last assistant message, kept until Pi stops retrying.
	pub(super) last_error: Option<String>,

	/// The stop reason of the last assistant message, as Pi names it.
	pub(super) last_stop: Option<String>,

	pub(super) configuration: Configuration,

	/// What the session cost so far, in dollars, as the assistant messages
	/// report it.
	pub(super) cost: f64,

	pub(super) dialogs: BTreeMap<String, Dialog>,
}

/// A command that the driver has not written to Pi yet.
struct HeldCommand {
	kind: &'static str,
	fields: Value,
}

/// A command as Pi reads it: the member `type` names the command, and
/// `id` comes back in the response.
#[derive(Serialize)]
struct Outgoing<'a> {
	id: &'a str,

	#[serde(rename = "type")]
	kind: &'a str,

	#[serde(flatten)]
	fields: Value,
}

impl Session {
	pub(super) fn new(identifier: &str, run: u64) -> Self {
		return Self {
			identifier: SessionIdentifier::new(identifier),
			run,
			next_command: 1,
			next_error: 1,
			changing_model: false,
			held: VecDeque::new(),
			running: false,
			assistant: None,
			tool_calls: BTreeMap::new(),
			last_error: None,
			last_stop: None,
			configuration: Configuration::default(),
			cost: 0.0,
			dialogs: BTreeMap::new(),
		};
	}

	/// The commands that read what the session needs to show: its state, the
	/// models, the thinking levels and the slash commands.
	pub(super) fn start_requests(&mut self) -> Vec<Action> {
		return vec![
			self.send("get_state", Value::Null),
			self.send("get_available_models", Value::Null),
			self.send("get_available_thinking_levels", Value::Null),
			self.send("get_commands", Value::Null),
		];
	}

	/// Writes a command of Pi's RPC mode. `fields` holds its other members,
	/// as an object, or is null for a command that has none.
	pub(super) fn send(&mut self, kind: &str, fields: Value) -> Action {
		let id = format!("jade-{}", self.next_command);
		self.next_command += 1;

		let fields = match fields {
			Value::Null => Value::Object(serde_json::Map::new()),
			fields => fields,
		};

		return write_line(&Outgoing { id: &id, kind, fields });
	}

	/// Writes a command that must see the model and the thinking level that the
	/// commands before it set, or holds it until Pi answers the `set_model`
	/// that runs.
	///
	/// Pi starts each command as it reads it, without waiting for the one
	/// before. It ends a change of model by setting the thinking level to the
	/// person's default, which would replace a level that Pi got in the
	/// meantime (T-0154), and a prompt could start on the model before.
	pub(super) fn send_in_order(&mut self, kind: &'static str, fields: Value) -> Vec<Action> {
		self.held.push_back(HeldCommand { kind, fields });

		if self.changing_model {
			return Vec::new();
		}

		return self.release_held();
	}

	/// Pi answered a `set_model`, so the commands that waited can go.
	pub(super) fn on_model_answered(&mut self) -> Vec<Action> {
		self.changing_model = false;

		return self.release_held();
	}

	/// Drops the prompt that waits, and says whether there was one. Pi never
	/// got it, so it has no run to abort.
	pub(super) fn drop_held_prompt(&mut self) -> bool {
		let count = self.held.len();
		self.held.retain(|command| return command.kind != PROMPT);

		return self.held.len() < count;
	}

	/// Shows `text` in the transcript as a message of the agent, for what the
	/// session model has no place for, such as the error text of Pi.
	pub(super) fn notice(&mut self, text: &str) -> Action {
		let identifier = MessageIdentifier::new(format!("error-{}-{}", self.run, self.next_error));
		self.next_error += 1;

		return Action::emit(Update::SessionMessage(MessageUpdate {
			session: self.identifier.clone(),
			message: identifier,
			role: MessageRole::Assistant,
			content: Some(vec![ContentBlock::Text(TextContent::new(text))]),
		}));
	}

	/// Forgets what belongs to the turn that ended.
	pub(super) fn reset_turn(&mut self) {
		self.assistant = None;
		self.tool_calls.clear();
		self.last_error = None;
		self.last_stop = None;
	}

	/// Writes the held commands up to the next change of model, included.
	fn release_held(&mut self) -> Vec<Action> {
		let mut actions = Vec::with_capacity(self.held.len());

		while !self.changing_model
			&& let Some(HeldCommand { kind, fields }) = self.held.pop_front()
		{
			self.changing_model = kind == SET_MODEL;
			actions.push(self.send(kind, fields));
		}

		return actions;
	}
}

/// Writes one JSON value as a line of Pi's standard input.
pub(super) fn write_line(value: &impl Serialize) -> Action {
	let mut bytes = serde_json::to_vec(value).unwrap_or_default();
	bytes.push(b'\n');

	return Action::Write(bytes);
}
