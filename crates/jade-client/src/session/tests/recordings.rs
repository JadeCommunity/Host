//! Recordings of the session model for Claude Code and Pi (D-0040).
//!
//! A recording is the topic of a session as a host publishes it while an
//! agent runs: `recordings/<agent>-<name>.jsonl` holds one update with its
//! sequence number on each line, the snapshot of a new session first, and
//! `recordings/<agent>-<name>.expected.json` holds the state that the updates
//! must give.
//!
//! The updates come from the recordings of the agents' plugins, which hold the
//! actions that each driver returned for the real agent (T-0009, T-0038). The
//! conversion below adds what the host does around them: it adds the prompt to
//! the transcript, runs the turn, turns the requests to the person into
//! updates, and ends the turn, as `jade-host` does. `recordings_follow_the_plugin_recordings`
//! runs it again and fails when a file differs. Set `JADE_BLESS_RECORDINGS`
//! to write the files, and read them before you commit, because a model that
//! is wrong blesses its own mistakes.

use super::support::TestResult;
use super::support::message;
use super::support::state;
use super::support::tool_call;
use crate::SessionStatus;
use crate::session::SessionReading;
use crate::session::keeper::SessionKeeper;
use jade_protocol::ContentBlock;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::PlanEntryStatus;
use jade_protocol::PromptContent;
use jade_protocol::Question;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionStatus;
use jade_protocol::QuestionUpdate;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::Timestamp;
use jade_protocol::ToolCallCategory;
use jade_protocol::ToolCallStatus;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use jade_protocol::TurnUpdate;
use jade_protocol::Update;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

const SESSION: &str = "session-1";
const FIRST_MOMENT: u64 = 1_781_000_000_000;

/// The milliseconds between two moments that a conversion stamps.
const STEP: u64 = 1000;

/// The agents with a recording, and the folder that holds the recordings of
/// its plugin.
const AGENTS: [(&str, &str); 2] =
	[("claude-code", "../jade-plugin-claude-code/recordings"), ("pi", "../jade-plugin-pi/recordings")];

fn fixtures() -> PathBuf {
	return Path::new(env!("CARGO_MANIFEST_DIR")).join("src/session/tests/recordings");
}

/// What the host publishes for one session, in order.
struct Conversion {
	updates: Vec<Update>,
	session: SessionIdentifier,
	turn: TurnState,
	times: Option<TurnTimes>,
	waiting_for_person: bool,
	requests: Vec<PermissionRequest>,
	questions: Vec<Question>,
	prompts: u32,
	clock: u64,
}

impl Conversion {
	/// The topic of a session that was just created: a snapshot of its empty
	/// state.
	fn new(agent: &str) -> Result<Self, Box<dyn Error>> {
		let snapshot: SessionSnapshot = serde_json::from_value(json!({
			"details": {
				"identifier": SESSION,
				"agent": agent,
				"project": "project-1",
				"state": "active",
				"waitingForPerson": false,
				"createdAt": FIRST_MOMENT,
				"updatedAt": FIRST_MOMENT
			},
			"transcript": [],
			"plan": { "entries": [] },
			"configurationOptions": [],
			"slashCommands": [],
			"usage": {},
			"turn": { "state": "idle" },
			"permissionRequests": [],
			"questions": []
		}))?;

		return Ok(Self {
			updates: vec![Update::SessionSnapshot(Box::new(snapshot))],
			session: SessionIdentifier::new(SESSION),
			turn: TurnState::Idle,
			times: None,
			waiting_for_person: false,
			requests: Vec::new(),
			questions: Vec::new(),
			prompts: 0,
			clock: 0,
		});
	}

	/// Reads the steps of one recording of a plugin, which are JSON Lines.
	fn convert(agent: &str, recording: &str) -> Result<Self, Box<dyn Error>> {
		let mut conversion = Self::new(agent)?;

		for line in recording.lines() {
			let step: Value = serde_json::from_str(line)?;

			if let Some(command) = step.get("command") {
				conversion.command(command)?;
			}

			for action in actions(&step) {
				conversion.action(action)?;
			}
		}

		return Ok(conversion);
	}

	/// What the host does when a person asks for something. The agent's own
	/// reaction comes as actions.
	fn command(&mut self, command: &Value) -> TestResult {
		if let Some(prompt) = command.get("prompt") {
			return self.prompt(prompt);
		}

		if let Some(answer) = command.get("answerPermission") {
			let request = PermissionRequestIdentifier::new(string(&answer["request"])?);
			let option = PermissionOptionIdentifier::new(string(&answer["option"])?);

			return self.answer_permission(&request, option);
		}

		if let Some(answer) = command.get("answerQuestion") {
			let question = QuestionIdentifier::new(string(&answer["question"])?);
			let answer: QuestionAnswer = serde_json::from_value(answer["answer"].clone())?;

			return self.answer_question(&question, answer);
		}

		return Ok(());
	}

	fn action(&mut self, action: &Value) -> TestResult {
		if let Some(update) = action.get("emit") {
			// The host publishes what the driver emits as it came.
			self.updates.push(serde_json::from_value(update.clone())?);

			return Ok(());
		}

		if let Some(request) = action.get("askPermission") {
			self.ask_permission(serde_json::from_value(request.clone())?);

			return Ok(());
		}

		if let Some(question) = action.get("askQuestion") {
			self.ask_question(serde_json::from_value(question.clone())?);

			return Ok(());
		}

		if let Some(reason) = action.get("endTurn") {
			self.end_turn(serde_json::from_value(reason.clone())?);
		}

		if let Some(hint) = action.get("signInRequired") {
			self.sign_in_required(string(hint)?);
		}

		return Ok(());
	}

	/// What the host does when the driver says that the agent needs a sign-in:
	/// it ends the turn that runs as refused, and shows the hint as the error
	/// of the session.
	fn sign_in_required(&mut self, hint: &str) {
		if self.turn != TurnState::Idle {
			self.end_turn(Some(StopReason::Refused));
		}

		self.details(true, |update| {
			update.error = Some(Some(SessionError { message: hint.to_owned(), standard_error: Vec::new() }));
		});
	}

	fn prompt(&mut self, prompt: &Value) -> TestResult {
		let blocks: Vec<PromptContent> = match prompt {
			Value::String(text) => vec![serde_json::from_value(json!({ "type": "text", "text": text }))?],
			blocks => serde_json::from_value(blocks.clone())?,
		};

		self.prompts += 1;

		let prompt = MessageIdentifier::new(format!("prompt-{}", self.prompts));

		self.updates.push(serde_json::from_value(json!({
			"kind": "session/message",
			"session": SESSION,
			"message": prompt,
			"role": "user",
			"content": serde_json::to_value(&blocks)?
		}))?);

		self.turn = TurnState::Running;
		self.times = Some(TurnTimes { prompt, started_at: self.next_moment(), ended_at: None });
		self.publish_turn(None);
		self.details(true, |update| update.state = Some(SessionState::Working));

		return Ok(());
	}

	fn ask_permission(&mut self, request: PermissionRequest) {
		self.updates.push(permission_update(&self.session, &request));
		self.requests.push(request);
		self.wait_for_person();
	}

	fn ask_question(&mut self, question: Question) {
		self.updates.push(question_update(&self.session, &question));
		self.questions.push(question);
		self.wait_for_person();
	}

	fn answer_permission(
		&mut self,
		request: &PermissionRequestIdentifier,
		option: PermissionOptionIdentifier,
	) -> TestResult {
		let position = self
			.requests
			.iter()
			.position(|held| return held.identifier == *request)
			.ok_or("the answer is for a request that does not wait")?;

		let mut answered = self.requests.remove(position);
		answered.status = PermissionRequestStatus::Answered;
		answered.selected_option = Some(option);

		self.updates.push(permission_update(&self.session, &answered));
		self.stop_waiting();

		return Ok(());
	}

	fn answer_question(&mut self, question: &QuestionIdentifier, answer: QuestionAnswer) -> TestResult {
		let position = self
			.questions
			.iter()
			.position(|held| return held.identifier == *question)
			.ok_or("the answer is for a question that does not wait")?;

		let mut answered = self.questions.remove(position);
		answered.status = QuestionStatus::Answered;
		answered.answer = Some(answer);

		self.updates.push(question_update(&self.session, &answered));
		self.stop_waiting();

		return Ok(());
	}

	/// A running turn waits for the person, and the session says so.
	fn wait_for_person(&mut self) {
		if self.turn == TurnState::Running {
			self.turn = TurnState::WaitingForAnswer;
			self.publish_turn(None);
		}

		if !self.waiting_for_person {
			self.waiting_for_person = true;

			self.details(true, |update| update.waiting_for_person = Some(true));
		}
	}

	/// Once nothing waits for the person, the turn goes on.
	fn stop_waiting(&mut self) {
		if !self.requests.is_empty() || !self.questions.is_empty() {
			return;
		}

		if self.waiting_for_person {
			self.waiting_for_person = false;

			self.details(true, |update| update.waiting_for_person = Some(false));
		}

		if self.turn == TurnState::WaitingForAnswer {
			self.turn = TurnState::Running;
			self.publish_turn(None);
		}
	}

	/// The requests that still wait can no longer be answered.
	fn end_turn(&mut self, reason: Option<StopReason>) {
		for mut request in std::mem::take(&mut self.requests) {
			request.status = PermissionRequestStatus::Cancelled;
			self.updates.push(permission_update(&self.session, &request));
		}

		for mut question in std::mem::take(&mut self.questions) {
			question.status = QuestionStatus::Cancelled;
			self.updates.push(question_update(&self.session, &question));
		}

		if self.waiting_for_person {
			self.waiting_for_person = false;

			self.details(false, |update| update.waiting_for_person = Some(false));
		}

		let ended_at = self.next_moment();

		if self.turn != TurnState::Idle
			&& let Some(times) = &mut self.times
		{
			times.ended_at = Some(ended_at);
		}

		self.turn = TurnState::Idle;
		self.publish_turn(reason);
		self.details(true, |update| update.state = Some(SessionState::Active));
	}

	fn publish_turn(&mut self, stop_reason: Option<StopReason>) {
		self.updates.push(Update::SessionTurn(TurnUpdate {
			session: self.session.clone(),
			state: self.turn.clone(),
			stop_reason,
			times: self.times.clone(),
		}));
	}

	/// The moment that the next stamped update of the details carries. The
	/// host stamps the start or the end of a turn and the state of the session
	/// that follows it at once.
	const fn next_moment(&self) -> Timestamp {
		return Timestamp(FIRST_MOMENT + self.clock + STEP);
	}

	/// Publishes an update of the details that `change` fills in. With `stamp`,
	/// it carries the next moment as the time of the change.
	fn details(&mut self, stamp: bool, change: impl FnOnce(&mut SessionDetailsUpdate)) {
		let updated_at = stamp.then(|| {
			self.clock += STEP;

			return Timestamp(FIRST_MOMENT + self.clock);
		});

		let mut update = SessionDetailsUpdate {
			session: self.session.clone(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at,
			lines_added: None,
			lines_removed: None,
		};

		change(&mut update);

		self.updates.push(Update::SessionDetails(update));
	}

	/// The lines of the recording, which hold `{"sequence": n, "payload": update}`.
	fn lines(&self) -> Result<String, Box<dyn Error>> {
		let mut text = String::new();

		for (index, update) in self.updates.iter().enumerate() {
			let line = json!({ "sequence": index + 1, "payload": update });

			text.push_str(&serde_json::to_string(&line)?);
			text.push('\n');
		}

		return Ok(text);
	}
}

/// The actions that the driver returned for a step, of either plugin.
fn actions(step: &Value) -> &[Value] {
	let list = step
		.get("actions")
		.or_else(|| return step.get("expect"))
		.filter(|list| return list.is_array());

	let list = list.or_else(|| return step.get("expect").and_then(|expect| return expect.get("actions")));

	return list.and_then(Value::as_array).map_or(&[], Vec::as_slice);
}

fn string(value: &Value) -> Result<&str, Box<dyn Error>> {
	return Ok(value.as_str().ok_or("the recording has a value that is not a string")?);
}

fn permission_update(session: &SessionIdentifier, request: &PermissionRequest) -> Update {
	return Update::SessionPermissionRequest(PermissionRequestUpdate {
		session: session.clone(),
		request: request.identifier.clone(),
		tool_call: request.tool_call.clone(),
		title: request.title.clone(),
		options: request.options.clone(),
		status: request.status.clone(),
		selected_option: request.selected_option.clone(),
		answered_by: request.answered_by.clone(),
	});
}

fn question_update(session: &SessionIdentifier, question: &Question) -> Update {
	return Update::SessionQuestion(QuestionUpdate {
		session: session.clone(),
		question: question.identifier.clone(),
		title: question.title.clone(),
		detail: question.detail.clone(),
		input: question.input.clone(),
		status: question.status.clone(),
		answer: question.answer.clone(),
		answered_by: question.answered_by.clone(),
	});
}

/// The recordings of the sessions of one agent's plugin, as `(name, text)`,
/// by name. `models.jsonl` lists the models of the agent outside any session
/// (T-0078), so it is not one of them.
fn plugin_recordings(folder: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
	let mut recordings = Vec::new();

	for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(folder))? {
		let path = entry?.path();

		if path.extension().is_some_and(|extension| return extension == "jsonl") {
			let name = path
				.file_stem()
				.and_then(|stem| return stem.to_str())
				.ok_or("a recording has no name")?;

			if name == "models" {
				continue;
			}

			recordings.push((name.to_owned(), fs::read_to_string(&path)?));
		}
	}

	recordings.sort();

	return Ok(recordings);
}

/// The updates of a recording, with their sequence numbers.
fn read_lines(text: &str) -> Result<Vec<(u64, Update)>, Box<dyn Error>> {
	let mut updates = Vec::new();

	for line in text.lines() {
		let step: Value = serde_json::from_str(line)?;
		let sequence = step["sequence"].as_u64().ok_or("a line has no sequence")?;

		updates.push((sequence, serde_json::from_value(step["payload"].clone())?));
	}

	return Ok(updates);
}

/// What the model holds after the updates of a recording.
fn replay(updates: Vec<(u64, Update)>) -> (SessionKeeper, SessionReading) {
	let mut keeper = SessionKeeper::new();
	let mut reading = SessionReading::empty();

	for (sequence, update) in updates {
		let outcome = keeper.receive(&mut reading, sequence, update);

		assert!(!outcome.gap, "the recording skips a sequence number before {sequence}");
	}

	return (keeper, reading);
}

fn pretty<T>(value: &T) -> Result<String, Box<dyn Error>>
where
	T: Serialize,
{
	let mut bytes = Vec::new();
	let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
	let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);

	value.serialize(&mut serializer)?;
	bytes.push(b'\n');

	return Ok(String::from_utf8(bytes)?);
}

/// Every name of a recording of the model, with the agent that made it.
fn names() -> Result<Vec<(String, String)>, Box<dyn Error>> {
	let mut names = Vec::new();

	for (agent, folder) in AGENTS {
		for (name, _) in plugin_recordings(folder)? {
			names.push((agent.to_owned(), format!("{agent}-{name}")));
		}
	}

	return Ok(names);
}

#[test]
fn recordings_follow_the_plugin_recordings() -> TestResult {
	let bless = std::env::var_os("JADE_BLESS_RECORDINGS").is_some();

	if bless {
		fs::create_dir_all(fixtures())?;
	}

	let mut seen = Vec::new();

	for (agent, folder) in AGENTS {
		for (name, recording) in plugin_recordings(folder)? {
			let conversion = Conversion::convert(agent, &recording)?;
			let lines = conversion.lines()?;
			let name = format!("{agent}-{name}");

			let (_, reading) = replay(read_lines(&lines)?);
			let expected = pretty(&reading.state)?;

			if bless {
				fs::write(fixtures().join(format!("{name}.jsonl")), &lines)?;
				fs::write(fixtures().join(format!("{name}.expected.json")), &expected)?;
			}

			let stored = fs::read_to_string(fixtures().join(format!("{name}.jsonl")))?;
			assert!(
				stored == lines,
				"{name}.jsonl differs from the plugin recording: bless it, and read the difference"
			);

			seen.push(format!("{name}.jsonl"));
			seen.push(format!("{name}.expected.json"));
		}
	}

	// A recording of a plugin that was removed leaves its files behind.
	let mut files: Vec<String> = fs::read_dir(fixtures())?
		.map(|entry| return entry.map(|entry| return entry.file_name().to_string_lossy().into_owned()))
		.collect::<Result<_, _>>()?;

	files.sort();
	seen.sort();

	assert_eq!(files, seen, "the folder holds files that no plugin recording makes");

	return Ok(());
}

#[test]
fn a_replay_of_a_recording_gives_the_expected_state() -> TestResult {
	for (_, name) in names()? {
		let updates = read_lines(&fs::read_to_string(fixtures().join(format!("{name}.jsonl")))?)?;
		let count = u64::try_from(updates.len())?;

		let (keeper, reading) = replay(updates);

		let expected: SessionSnapshot =
			serde_json::from_str(&fs::read_to_string(fixtures().join(format!("{name}.expected.json")))?)?;

		assert_eq!(reading.state, Some(expected), "{name}");
		assert_eq!(reading.status, SessionStatus::Ready, "{name}");
		assert_eq!(keeper.sequence(), Some(count), "{name}");
	}

	return Ok(());
}

#[test]
fn a_replay_that_repeats_every_update_gives_the_same_state() -> TestResult {
	for (_, name) in names()? {
		let updates = read_lines(&fs::read_to_string(fixtures().join(format!("{name}.jsonl")))?)?;

		let repeated: Vec<(u64, Update)> = updates
			.iter()
			.flat_map(|(sequence, update)| return [(*sequence, update.clone()), (*sequence, update.clone())])
			.collect();

		let (_, once) = replay(updates);
		let (_, twice) = replay(repeated);

		assert_eq!(once.state, twice.state, "{name}");
	}

	return Ok(());
}

fn recorded(name: &str) -> Result<Vec<(u64, Update)>, Box<dyn Error>> {
	return read_lines(&fs::read_to_string(fixtures().join(format!("{name}.jsonl")))?);
}

/// The model after the updates of a recording up to the first one that
/// `stop` accepts, that one included.
fn replay_until(name: &str, stop: impl Fn(&Update) -> bool) -> Result<SessionReading, Box<dyn Error>> {
	let mut updates = recorded(name)?;
	let position = updates
		.iter()
		.position(|(_, update)| return stop(update))
		.ok_or("the recording has no update to stop at")?;

	updates.truncate(position + 1);

	return Ok(replay(updates).1);
}

// The tests below check what a person reads in some recordings, so that a
// blessed file that is wrong shows up.

#[test]
fn a_command_that_the_person_allowed_ran_and_the_turn_ended() -> TestResult {
	let (_, reading) = replay(recorded("claude-code-permission-allowed")?);
	let state = state(&reading)?;

	assert_eq!(state.permission_requests, []);
	assert_eq!(state.turn.state, TurnState::Idle);
	assert_eq!(state.turn.stop_reason, Some(StopReason::TurnEnded));
	assert!(!state.details.waiting_for_person);
	assert_eq!(state.details.state, SessionState::Active);
	assert_eq!(state.usage.cost.as_ref().map(|cost| return cost.currency.as_str()), Some("USD"));

	let tool_call = tool_call(&reading, "toolu_01")?;
	assert_eq!(tool_call.status, ToolCallStatus::Completed);
	assert_eq!(tool_call.category, ToolCallCategory::Execute);

	assert_eq!(message(&reading, "msg_02")?.content, [ContentBlock::Text(TextContent::new("Done."))]);

	return Ok(());
}

#[test]
fn a_command_that_the_person_refused_was_cancelled() -> TestResult {
	let (_, reading) = replay(recorded("claude-code-permission-refused")?);

	assert_eq!(tool_call(&reading, "toolu_01")?.status, ToolCallStatus::Cancelled);
	assert_eq!(state(&reading)?.permission_requests, []);

	return Ok(());
}

#[test]
fn a_request_waits_while_the_turn_waits_for_the_answer() -> TestResult {
	let reading = replay_until("claude-code-permission-allowed", |update| {
		return matches!(update, Update::SessionPermissionRequest(_));
	})?;

	let asked = state(&reading)?;

	assert_eq!(asked.permission_requests.len(), 1);
	assert_eq!(asked.permission_requests[0].title, "Run touch marker.txt");
	assert_eq!(asked.permission_requests[0].options.len(), 2);
	assert_eq!(asked.turn.state, TurnState::Running, "the turn changes state with the next update");

	let waiting_for_person = |update: &Update| {
		return matches!(update, Update::SessionDetails(details) if details.waiting_for_person == Some(true));
	};

	let reading = replay_until("claude-code-permission-allowed", waiting_for_person)?;
	let waiting = state(&reading)?;

	assert_eq!(waiting.turn.state, TurnState::WaitingForAnswer);
	assert!(waiting.details.waiting_for_person);
	assert_eq!(waiting.permission_requests.len(), 1);

	return Ok(());
}

#[test]
fn a_question_waits_for_the_answer() -> TestResult {
	let reading = replay_until("pi-extension-dialogs", |update| return matches!(update, Update::SessionQuestion(_)))?;
	let state = state(&reading)?;

	assert_eq!(state.questions.len(), 1);
	assert_eq!(state.questions[0].title, "Which colour?");
	assert_eq!(state.questions[0].status, QuestionStatus::Pending);
	assert!(matches!(&state.questions[0].input, QuestionInput::Choice(choice) if choice.options.len() == 3));

	return Ok(());
}

#[test]
fn a_cancelled_turn_says_so() -> TestResult {
	for name in ["claude-code-cancelled", "pi-cancel"] {
		let (_, reading) = replay(recorded(name)?);
		let state = state(&reading)?;

		assert_eq!(state.turn.state, TurnState::Idle, "{name}");
		assert_eq!(state.turn.stop_reason, Some(StopReason::Cancelled), "{name}");
	}

	return Ok(());
}

#[test]
fn every_prompt_of_a_recording_has_the_times_of_its_turn() -> TestResult {
	for (_, name) in names()? {
		let (_, reading) = replay(recorded(&name)?);
		let state = state(&reading)?;

		let prompts: Vec<&MessageIdentifier> = state
			.transcript
			.iter()
			.filter_map(|entry| {
				return match entry {
					TranscriptEntry::Message(message) if message.role == MessageRole::User => Some(&message.identifier),
					_ => None,
				};
			})
			.collect();

		let timed: Vec<&MessageIdentifier> = state.turn_times.iter().map(|times| return &times.prompt).collect();

		assert_eq!(timed, prompts, "{name}");

		for times in &state.turn_times {
			assert!(times.ended_at > Some(times.started_at), "{name}: {times:?}");
		}
	}

	return Ok(());
}

#[test]
fn a_turn_that_waits_for_an_answer_has_a_start_and_no_end() -> TestResult {
	let reading = replay_until("pi-extension-dialogs", |update| {
		return matches!(update, Update::SessionTurn(turn) if turn.state == TurnState::WaitingForAnswer);
	})?;

	let times = &state(&reading)?.turn_times;

	assert_eq!(times.len(), 1);
	assert_eq!(times[0].prompt.as_str(), "prompt-1");
	assert_eq!(times[0].ended_at, None);

	return Ok(());
}

#[test]
fn the_plan_and_the_diffs_of_a_recording_are_in_the_state() -> TestResult {
	let (_, reading) = replay(recorded("claude-code-edits-and-plan")?);
	let state = state(&reading)?;

	assert_eq!(state.plan.entries.len(), 2);

	for entry in &state.plan.entries {
		assert_eq!(entry.status, PlanEntryStatus::Completed);
	}

	let entries = state.transcript.iter();
	let diffs = entries.filter(|entry| return matches!(entry, TranscriptEntry::Diff(_))).count();

	assert_eq!(diffs, 2);

	return Ok(());
}

#[test]
fn a_request_that_the_person_allowed_closes_with_the_option() -> TestResult {
	let (_, reading) = replay(recorded("claude-code-permission-allowed")?);

	let [crate::Ask::Permission(closed)] = reading.closed.as_slice() else {
		return Err(format!("one closed permission request, not {:?}", reading.closed).into());
	};

	assert_eq!(closed.title, "Run touch marker.txt");
	assert_eq!(closed.status, PermissionRequestStatus::Answered);
	assert_eq!(closed.selected_option.as_ref().map(|option| return option.as_str()), Some("allow"));

	return Ok(());
}
