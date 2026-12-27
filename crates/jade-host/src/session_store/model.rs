use super::lines::LineCount;
use super::requests::Ask;
use super::requests::Requests;
use crate::socket::Payload;
use jade_protocol::ConfigurationOption;
use jade_protocol::ContentBlock;
use jade_protocol::Diff;
use jade_protocol::DiffIdentifier;
use jade_protocol::DiffUpdate;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageUpdate;
use jade_protocol::Plan;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionSnapshot;
use jade_protocol::SlashCommand;
use jade_protocol::StopReason;
use jade_protocol::ToolCall;
use jade_protocol::ToolCallCategory;
use jade_protocol::ToolCallIdentifier;
use jade_protocol::ToolCallStatus;
use jade_protocol::ToolCallUpdate;
use jade_protocol::TranscriptEntry;
use jade_protocol::TranscriptMessage;
use jade_protocol::Turn;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use jade_protocol::Update;
use jade_protocol::Usage;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;

/// The parts of a session that an update replaces whole, which the store
/// keeps together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extras {
	pub plan: Plan,
	pub configuration_options: Vec<ConfigurationOption>,
	pub slash_commands: Vec<SlashCommand>,
	pub usage: Usage,

	/// The turn, so that a session shows how its last turn ended after the
	/// host restarted.
	pub turn: Turn,

	/// When each turn ran, oldest first. A store that a host wrote before it
	/// kept them has none.
	#[serde(default)]
	pub turn_times: Vec<TurnTimes>,
}

/// What an update changed in what the host keeps of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
	/// The fields of the session that the index has.
	Details,

	/// The entry of the transcript at this position.
	Entry(usize),

	/// The plan, the configuration options, the slash commands, the usage or
	/// the turn.
	Extras,

	/// The ask of the agent at this position of the asks of the session.
	Request(usize),

	/// The queue of the session.
	Queue,

	/// A prompt of the queue became the entry of the transcript at this position.
	Taken(usize),

	/// Nothing, as for an update of another topic or of a kind that this host
	/// does not know.
	Nothing,
}

/// What identifies an entry of the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum EntryKey {
	Message(MessageIdentifier),
	ToolCall(ToolCallIdentifier),
	Diff(DiffIdentifier),
}

impl EntryKey {
	fn of(entry: &TranscriptEntry) -> Option<Self> {
		return match entry {
			TranscriptEntry::Message(message) => Some(Self::Message(message.identifier.clone())),
			TranscriptEntry::ToolCall(tool_call) => Some(Self::ToolCall(tool_call.identifier.clone())),
			TranscriptEntry::Diff(diff) => Some(Self::Diff(diff.identifier.clone())),
			TranscriptEntry::Unknown(_) => None,
		};
	}
}

/// A session's state besides its details, in the host's session model
/// (D-0040): the transcript, the parts that an update replaces whole, the asks
/// of the agent, and the prompts that wait. The updates of the session's topic
/// build it, as they build a client's copy.
#[derive(Debug, Clone, Default)]
pub struct SessionContent {
	transcript: Vec<TranscriptEntry>,
	positions: HashMap<EntryKey, usize>,
	extras: Extras,
	requests: Requests,
	queue: PromptQueue,

	/// The lines of each diff, so that a diff that replaces another counts
	/// once, and their sum.
	diff_lines: HashMap<DiffIdentifier, LineCount>,
	lines: LineCount,
}

impl SessionContent {
	/// The content that the store kept: a transcript, its extras, the asks of the
	/// agent and what waits.
	pub fn new(transcript: Vec<TranscriptEntry>, extras: Extras, asks: Vec<Ask>, queue: PromptQueue) -> Self {
		let positions = transcript
			.iter()
			.enumerate()
			.filter_map(|(position, entry)| return Some((EntryKey::of(entry)?, position)))
			.collect();

		let mut diff_lines = HashMap::new();
		let mut lines = LineCount::default();

		for entry in &transcript {
			let TranscriptEntry::Diff(diff) = entry else {
				continue;
			};

			let count = LineCount::of(diff);

			// A transcript holds each diff once, but the sum must not depend on it.
			if let Some(previous) = diff_lines.insert(diff.identifier.clone(), count) {
				lines -= previous;
			}

			lines += count;
		}

		return Self { transcript, positions, extras, requests: Requests::new(asks), queue, diff_lines, lines };
	}

	/// The lines that the diffs of the session added and removed.
	pub const fn lines(&self) -> LineCount {
		return self.lines;
	}

	/// The entries of the transcript from the message `identifier` on, or none when
	/// the transcript does not have it.
	pub fn entries_from(&self, identifier: &MessageIdentifier) -> &[TranscriptEntry] {
		let position = self.positions.get(&EntryKey::Message(identifier.clone()));

		return position.map_or(&[], |position| return &self.transcript[*position..]);
	}

	/// The title of the tool call that runs in the turn of `prompt`, the newest one
	/// when several do.
	pub fn running_tool(&self, prompt: &MessageIdentifier) -> Option<String> {
		return self.entries_from(prompt).iter().rev().find_map(|entry| {
			return match entry {
				TranscriptEntry::ToolCall(tool_call) if tool_call.status == ToolCallStatus::Running => {
					Some(tool_call.title.clone())
				}
				_ => None,
			};
		});
	}

	/// Every entry of the transcript.
	pub fn transcript(&self) -> &[TranscriptEntry] {
		return &self.transcript;
	}

	/// The entry of the transcript at `position`.
	pub fn entry(&self, position: usize) -> Option<&TranscriptEntry> {
		return self.transcript.get(position);
	}

	/// The content of the message `identifier`, which is empty for one that the
	/// transcript does not have.
	pub fn message(&self, identifier: &MessageIdentifier) -> &[ContentBlock] {
		let position = self.positions.get(&EntryKey::Message(identifier.clone()));

		return match position.and_then(|position| return self.transcript.get(*position)) {
			Some(TranscriptEntry::Message(message)) => &message.content,
			_ => &[],
		};
	}

	pub const fn extras(&self) -> &Extras {
		return &self.extras;
	}

	pub const fn turn(&self) -> &Turn {
		return &self.extras.turn;
	}

	/// The permission requests and questions of the agent.
	pub const fn requests(&self) -> &Requests {
		return &self.requests;
	}

	/// The prompts that wait for the turn to end.
	pub const fn queue(&self) -> &PromptQueue {
		return &self.queue;
	}

	/// The snapshot of the session as an update, with `details` as the index
	/// has them. It lists the asks that wait, and leaves out those that were
	/// answered or cancelled.
	///
	/// A transcript can take hundreds of megabytes, so the snapshot holds the
	/// transcript itself while the host writes it as JSON, and no copy of it
	/// (T-0151).
	pub fn snapshot(&mut self, details: Session) -> Payload {
		let (permission_requests, questions) = self.requests.pending_for_client();

		let mut update = Update::SessionSnapshot(Box::new(SessionSnapshot {
			details,
			transcript: std::mem::take(&mut self.transcript),
			plan: self.extras.plan.clone(),
			configuration_options: self.extras.configuration_options.clone(),
			slash_commands: self.extras.slash_commands.clone(),
			usage: self.extras.usage.clone(),
			turn: self.extras.turn.clone(),
			turn_times: self.extras.turn_times.clone(),
			permission_requests,
			questions,
			queue: self.queue.clone(),
		}));

		let written = Payload::new(&update);

		if let Update::SessionSnapshot(snapshot) = &mut update {
			self.transcript = std::mem::take(&mut snapshot.transcript);
		}

		return written.expect("a snapshot of the session model encodes as JSON");
	}

	/// Ends what the agent left running when the host stopped without ending
	/// it, as after a crash: the turn ends as interrupted by the host (D-0042),
	/// and what waited for an answer is cancelled. Returns what changed.
	///
	/// The times of the turn keep no end, because the host does not know when
	/// it stopped. A queue is paused, which the store does not keep, so it is no
	/// change.
	pub fn interrupt(&mut self) -> Vec<Change> {
		let mut changes: Vec<Change> = self.requests.cancel_pending().into_iter().map(Change::Request).collect();

		if self.extras.turn.state != TurnState::Idle {
			self.extras.turn = Turn { state: TurnState::Idle, stop_reason: Some(StopReason::HostStopped) };

			if let Some(times) = self.extras.turn_times.last_mut() {
				times.stop_reason = Some(StopReason::HostStopped);
			}

			changes.push(Change::Extras);
		}

		if !self.queue.is_empty() {
			self.queue.paused = Some(QueuePause::HostStopped);
		}

		return changes;
	}

	/// Applies an update of the session's topic, except one of its details,
	/// which [`apply_details`] applies.
	pub fn apply(&mut self, update: &Update) -> Change {
		let queue_changed = self.queue.apply(update);

		return match update {
			Update::SessionMessage(message) => match (self.upsert_message(message), queue_changed) {
				(Change::Entry(position), true) => Change::Taken(position),
				(change, _) => change,
			},
			Update::SessionQueuedPrompt(_) | Update::SessionQueue(_) if queue_changed => Change::Queue,
			Update::SessionMessageChunk(chunk) => self.append_chunk(chunk),
			Update::SessionToolCall(tool_call) => self.upsert_tool_call(tool_call),
			Update::SessionDiff(diff) => self.upsert_diff(diff),
			Update::SessionPlan(plan) => {
				self.extras.plan.entries.clone_from(&plan.entries);

				Change::Extras
			}
			Update::SessionConfigurationOptions(options) => {
				self.extras.configuration_options.clone_from(&options.configuration_options);

				Change::Extras
			}
			Update::SessionSlashCommands(commands) => {
				self.extras.slash_commands.clone_from(&commands.slash_commands);

				Change::Extras
			}
			Update::SessionUsage(usage) => {
				self.extras.usage = usage.usage.clone();

				Change::Extras
			}
			Update::SessionTurn(turn) => {
				self.extras.turn = Turn { state: turn.state.clone(), stop_reason: turn.stop_reason.clone() };

				if let Some(times) = &turn.times {
					upsert_turn_times(&mut self.extras.turn_times, times);
				}

				Change::Extras
			}
			Update::SessionPermissionRequest(_) | Update::SessionQuestion(_) => {
				self.requests.apply(update).map_or(Change::Nothing, Change::Request)
			}
			// The host takes snapshots itself and never publishes one as an
			// update of the log, and the details are not content.
			_ => Change::Nothing,
		};
	}

	fn upsert_message(&mut self, update: &MessageUpdate) -> Change {
		let key = EntryKey::Message(update.message.clone());

		if let Some(position) = self.positions.get(&key).copied() {
			if let Some(TranscriptEntry::Message(message)) = self.transcript.get_mut(position) {
				message.role = update.role.clone();

				if let Some(content) = &update.content {
					message.content.clone_from(content);
				}
			}

			return Change::Entry(position);
		}

		let message = TranscriptMessage {
			identifier: update.message.clone(),
			role: update.role.clone(),
			content: update.content.clone().unwrap_or_default(),
			senders: update.senders.clone(),
		};

		return self.push(key, TranscriptEntry::Message(message));
	}

	fn append_chunk(&mut self, chunk: &MessageChunk) -> Change {
		let key = EntryKey::Message(chunk.message.clone());

		if let Some(position) = self.positions.get(&key).copied() {
			if let Some(TranscriptEntry::Message(message)) = self.transcript.get_mut(position) {
				chunk.content.append_to(&mut message.content);
			}

			return Change::Entry(position);
		}

		let message = TranscriptMessage {
			identifier: chunk.message.clone(),
			role: chunk.role.clone(),
			content: vec![chunk.content.clone()],
			senders: Vec::new(),
		};

		return self.push(key, TranscriptEntry::Message(message));
	}

	fn upsert_tool_call(&mut self, update: &ToolCallUpdate) -> Change {
		let key = EntryKey::ToolCall(update.tool_call.clone());

		if let Some(position) = self.positions.get(&key).copied() {
			if let Some(TranscriptEntry::ToolCall(tool_call)) = self.transcript.get_mut(position) {
				change_tool_call(tool_call, update);
			}

			return Change::Entry(position);
		}

		let mut tool_call = ToolCall {
			identifier: update.tool_call.clone(),
			parent: None,
			title: String::new(),
			command: None,
			category: ToolCallCategory::Other,
			status: ToolCallStatus::Pending,
			content: Vec::new(),
			locations: Vec::new(),
			started_session: None,
		};

		change_tool_call(&mut tool_call, update);

		return self.push(key, TranscriptEntry::ToolCall(tool_call));
	}

	fn upsert_diff(&mut self, update: &DiffUpdate) -> Change {
		let key = EntryKey::Diff(update.diff.clone());

		let diff = Diff {
			identifier: update.diff.clone(),
			tool_call: update.tool_call.clone(),
			path: update.path.clone(),
			old_text: update.old_text.clone(),
			new_text: update.new_text.clone(),
		};

		let count = LineCount::of(&diff);

		if let Some(previous) = self.diff_lines.insert(update.diff.clone(), count) {
			self.lines -= previous;
		}

		self.lines += count;

		if let Some(position) = self.positions.get(&key).copied() {
			if let Some(entry) = self.transcript.get_mut(position) {
				*entry = TranscriptEntry::Diff(diff);
			}

			return Change::Entry(position);
		}

		return self.push(key, TranscriptEntry::Diff(diff));
	}

	fn push(&mut self, key: EntryKey, entry: TranscriptEntry) -> Change {
		let position = self.transcript.len();

		self.transcript.push(entry);
		self.positions.insert(key, position);

		return Change::Entry(position);
	}
}

/// Applies an update of the details of a session. A field left out stays.
pub fn apply_details(details: &mut Session, update: &SessionDetailsUpdate) {
	if let Some(agent_session) = &update.agent_session {
		details.agent_session = Some(agent_session.clone());
	}

	if let Some(title) = &update.title {
		details.title = Some(title.clone());
	}

	if let Some(state) = &update.state {
		details.state = state.clone();
	}

	if let Some(waiting_for_person) = update.waiting_for_person {
		details.waiting_for_person = waiting_for_person;
	}

	if let Some(settles_after_turn) = update.settles_after_turn {
		details.settles_after_turn = settles_after_turn;
	}

	if let Some(queue_paused) = update.queue_paused {
		details.queue_paused = queue_paused;
	}

	if let Some(woken_too_often) = update.woken_too_often {
		details.woken_too_often = woken_too_often;
	}

	if let Some(worktrees) = &update.worktrees {
		details.worktrees.clone_from(worktrees);
	}

	if let Some(error) = &update.error {
		details.error.clone_from(error);
	}

	if let Some(updated_at) = update.updated_at {
		details.updated_at = updated_at;
	}

	if let Some(lines_added) = update.lines_added {
		details.lines_added = lines_added;
	}

	if let Some(lines_removed) = update.lines_removed {
		details.lines_removed = lines_removed;
	}
}

/// Replaces the times of the turn that `times.prompt` started, or adds them
/// for a turn that starts.
fn upsert_turn_times(list: &mut Vec<TurnTimes>, times: &TurnTimes) {
	match list.iter_mut().rev().find(|held| return held.prompt == times.prompt) {
		Some(held) => held.clone_from(times),
		None => list.push(times.clone()),
	}
}

fn change_tool_call(tool_call: &mut ToolCall, update: &ToolCallUpdate) {
	if let Some(parent) = &update.parent {
		tool_call.parent = Some(parent.clone());
	}

	if let Some(title) = &update.title {
		tool_call.title.clone_from(title);
	}

	if let Some(command) = &update.command {
		tool_call.command = Some(command.clone());
	}

	if let Some(category) = &update.category {
		tool_call.category = category.clone();
	}

	if let Some(status) = &update.status {
		tool_call.status = status.clone();
	}

	if let Some(content) = &update.content {
		tool_call.content.clone_from(content);
	}

	if let Some(locations) = &update.locations {
		tool_call.locations.clone_from(locations);
	}

	if let Some(started_session) = &update.started_session {
		tool_call.started_session = Some(started_session.clone());
	}
}
