use self::family::Family;
use self::overview::Overview;
use self::overview::Sign;
use self::report::ReportNotes;
use super::identifier::now;
use super::identifier::random_identifier;
use super::prompt::CheckedPrompt;
use super::thought::keep_times;
use super::thought::time_piece;
use super::title::is_blank;
use super::title::title_for;
use crate::session_store::Ask;
use crate::session_store::Besides;
use crate::session_store::ReportMarks;
use crate::session_store::Requests;
use crate::session_store::SessionCache;
use crate::session_store::SessionIndex;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredImage;
use crate::session_store::StoredSession;
use crate::session_store::Watcher;
use crate::settings::HostSettings;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::AgentModel;
use jade_protocol::BooleanValue;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::ContentBlock;
use jade_protocol::ImageSupport;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageSender;
use jade_protocol::MessageUpdate;
use jade_protocol::ModelChoice;
use jade_protocol::Plan;
use jade_protocol::SelectValue;
use jade_protocol::SenderPurpose;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionSetConfigurationOptionError;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use jade_protocol::TurnUpdate;
use jade_protocol::Update;
use jade_protocol::current_model;
use jade_protocol::images_taken;
use jade_protocol::method::reason::ConfigurationOptionNotFound;
use jade_protocol::method::reason::ConfigurationOptionValueInvalid;
use jade_protocol::method::reason::ImagesNotTaken;
use jade_protocol::method::reason::QueueFull;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

mod family;
mod overview;
mod queue;
mod reading;
mod report;

pub(super) use self::queue::SentNow;

/// What the host knows about one session, and the topic that tells its
/// subscribers. The task of the session's agent changes it, and the methods
/// read it.
///
/// Every change goes through the session's cache under the lock, so that the
/// updates on the topic come in the order of the changes, and a snapshot
/// matches its sequence number.
pub(super) struct SessionRecord {
	identifier: SessionIdentifier,
	plugin: String,
	folder: PathBuf,
	topic: Topic,
	pick: SessionPick,
	family: Family,
	overview: Overview,
	settings: Arc<HostSettings>,
	state: Mutex<RecordState>,
}

/// What the person picked for a new session, from what its agent offers. The
/// host checked it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SessionPick {
	/// The model and its effort (T-0078).
	pub model: Option<ModelChoice>,

	/// The permission mode (T-0152).
	pub mode: Option<String>,
}

struct RecordState {
	cache: SessionCache,

	/// The model that the driver was asked to change to, until the options that
	/// it gives say whether the agent did. A prompt that comes meanwhile runs on
	/// this one.
	asked_model: Option<String>,

	/// The prompt of the queue that the person sent now. It goes before the
	/// others when the turn ends, whichever way that ends.
	sent_now: Option<MessageIdentifier>,

	/// Whether the turn ended and the next prompt of the queue follows it. The
	/// session works all the while.
	goes_on: bool,

	/// Whether the session settled, so its agent has nothing more to do. A prompt,
	/// a change of an option and the person who brings the session back need it
	/// again.
	releases_agent: bool,

	/// Whether a turn ended and its agent's task has not dealt with what follows
	/// from it for other sessions.
	ended_turn: bool,

	/// Whether the person deleted the session.
	standing: Standing,

	/// What the parent of the session heard of it.
	report_marks: ReportMarks,

	report_notes: ReportNotes,

	/// How many times in a row other sessions woke the agent, without a word of the
	/// person. A host that starts counts from zero, because nothing goes on then
	/// without the person.
	wakes: u64,
}

/// Whether the person wants a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
	Kept,

	/// The person deleted it, and the agent keeps its history (D-0080). Until they
	/// write to it or bring it back, no report wakes it, and it settles whatever
	/// those that it started do.
	Deleted,
}

/// A turn that starts, with the message that starts it.
struct TurnStart<'a> {
	message: MessageIdentifier,
	content: Vec<ContentBlock>,

	/// The images of a prompt that did not wait. Those of one that did are in the
	/// store already.
	images: &'a [StoredImage],

	/// Who wrote the blocks, when no person did.
	senders: Vec<MessageSender>,

	/// The sessions whose reports the message has, each with the last turn that it
	/// tells about.
	reported: &'a [(SessionIdentifier, MessageIdentifier)],
}

impl TurnStart<'_> {
	/// A turn that a text of the person starts.
	const fn new(message: MessageIdentifier, content: Vec<ContentBlock>) -> Self {
		return Self { message, content, images: &[], senders: Vec::new(), reported: &[] };
	}
}

impl RecordState {
	/// The options that the driver gave last.
	fn options(&mut self) -> &[ConfigurationOption] {
		return &self.cache.content().extras().configuration_options;
	}

	/// The driver gave `options`. They settle a change of the model when they
	/// show it, and when they repeat the ones before, which is how a driver says
	/// that the agent refused the change.
	fn settle_model(&mut self, options: &[ConfigurationOption]) {
		if current_model(options) == self.asked_model.as_deref() || options == self.options() {
			self.asked_model = None;
		}
	}
}

/// Where the records of a host keep their sessions (T-0011).
pub(super) struct Storage {
	pub store: Arc<SessionStore>,
	pub index: Arc<SessionIndex>,

	/// The settings of the host, which say when an agent was woken too often.
	pub settings: Arc<HostSettings>,
}

impl SessionRecord {
	/// A session that enters the index now, with an empty transcript, and
	/// starts with `pick`.
	pub(super) fn create(
		details: Session,
		plugin: String,
		folder: PathBuf,
		pick: SessionPick,
		storage: &Storage,
	) -> Arc<Self> {
		return Arc::new_cyclic(|record| {
			let topic = session_topic(record, 0, storage);

			let cache = SessionCache::create(
				details,
				&plugin,
				&folder,
				topic.clone(),
				Arc::clone(&storage.store),
				Arc::clone(&storage.index),
			)
			.watched_by(watcher(record));

			return Self::from_cache(cache, plugin, folder, topic, pick, ReportMarks::default(), storage);
		});
	}

	/// A session that the store kept. Its topic goes on from its newest
	/// sequence number, and its transcript loads when something needs it.
	pub(super) fn restore(stored: StoredSession, storage: &Storage) -> Arc<Self> {
		return Arc::new_cyclic(|record| {
			let topic = session_topic(record, stored.sequence, storage);

			let cache = SessionCache::restore(
				stored.details,
				stored.facts,
				topic.clone(),
				Arc::clone(&storage.store),
				Arc::clone(&storage.index),
			)
			.watched_by(watcher(record));

			let StoredSession { plugin, folder, report_marks, .. } = stored;

			return Self::from_cache(cache, plugin, folder, topic, SessionPick::default(), report_marks, storage);
		});
	}

	pub(super) const fn identifier(&self) -> &SessionIdentifier {
		return &self.identifier;
	}

	/// The identifier of the plugin that drives the session.
	pub(super) fn plugin(&self) -> &str {
		return &self.plugin;
	}

	/// The folder where the agent runs.
	pub(super) fn folder(&self) -> &Path {
		return &self.folder;
	}

	/// The topic of the session, `session/<identifier>`.
	pub(super) const fn topic(&self) -> &Topic {
		return &self.topic;
	}

	/// The session as the index has it.
	pub(super) fn details(&self) -> Session {
		return self.lock().cache.details().clone();
	}

	pub(super) fn turn(&self) -> TurnState {
		return self.lock().cache.content().turn().state.clone();
	}

	/// The plan that the session showed last.
	pub(super) fn plan(&self) -> Plan {
		return self.lock().cache.content().extras().plan.clone();
	}

	/// Reads the conversation from the database, unless that worked before. Every
	/// request that needs it does this first, so that the person hears why it fails.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read. The next call tries again.
	pub(super) fn load(&self) -> Result<(), StoreError> {
		return self.lock().cache.load();
	}

	/// The whole state of the session, with the sequence number of the newest
	/// update that it reflects.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub(super) fn snapshot(&self) -> Result<Snapshot, StoreError> {
		return self.lock().cache.snapshot();
	}

	/// Keeps what the host needs from an update of the driver, then publishes
	/// it.
	///
	/// From the details, the host takes the agent's session and the title. The
	/// state of the session, its error, whether it waits for the person and
	/// whether it settles after its turn are the host's own. A blank title says
	/// that the agent has none, so the session keeps the title it has (T-0153). A
	/// started session keeps the one that its parent gave (T-0200).
	///
	/// The thoughts of a message get the times that the host saw (T-0181).
	pub(super) fn apply_driver_update(&self, mut update: Update) {
		let mut state = self.lock();

		match &mut update {
			Update::SessionDetails(details) => {
				let update = SessionDetailsUpdate {
					agent_session: details.agent_session.clone(),
					title: details
						.title
						.clone()
						.filter(|title| return !is_blank(title) && state.cache.details().parent.is_none()),
					updated_at: Some(details.updated_at.unwrap_or_else(now)),
					..SessionDetailsUpdate::new(self.identifier.clone())
				};

				state.cache.publish(&Update::SessionDetails(update));

				return;
			}
			Update::SessionConfigurationOptions(options) => state.settle_model(&options.configuration_options),
			Update::SessionMessageChunk(chunk) => {
				time_piece(state.cache.content().message(&chunk.message), chunk, now());
			}
			Update::SessionMessage(message) => {
				if let Some(content) = &mut message.content {
					keep_times(state.cache.content().message(&message.message), content);
				}
			}
			_ => {}
		}

		state.cache.publish(&update);

		drop(state);
	}

	/// Starts a turn with `prompt`, or keeps it in the queue while the session works
	/// and when it has to wait for the person. The message says which one.
	///
	/// # Errors
	///
	/// Fails when the queue takes no more prompts.
	pub(super) fn take_prompt(&self, prompt: &CheckedPrompt) -> Result<SessionPromptResult, QueueFull> {
		let mut state = self.lock();

		// A session also works between two turns, when its queue goes on.
		if state.cache.details().state == SessionState::Working || self.keeps_waiting(&mut state, prompt) {
			let message = self.queue_prompt(&mut state, prompt)?;

			return Ok(SessionPromptResult { message, queued: true });
		}

		let message = MessageIdentifier::new(random_identifier());

		let start = TurnStart {
			images: &prompt.images,
			senders: prompt.senders.clone(),
			..TurnStart::new(message.clone(), prompt.content.clone())
		};

		self.start_turn(&mut state, start);
		drop(state);

		return Ok(SessionPromptResult { message, queued: false });
	}

	/// Keeps `prompt` in the queue while the session works, which needs no agent. So it
	/// waits there also when the agent just died, and the person decides whether it still
	/// goes. Gives nothing when the session rests.
	///
	/// # Errors
	///
	/// Fails when the queue takes no more prompts.
	pub(super) fn queue_while_working(&self, prompt: &CheckedPrompt) -> Option<Result<SessionPromptResult, QueueFull>> {
		let mut state = self.lock();

		return (state.cache.details().state == SessionState::Working).then(|| {
			let message = self.queue_prompt(&mut state, prompt)?;

			return Ok(SessionPromptResult { message, queued: true });
		});
	}

	/// The prompt of the turn that runs.
	pub(super) fn running_prompt(&self) -> Option<MessageIdentifier> {
		return running_prompt(&mut self.lock());
	}

	/// The turn ends, with the reason the agent or the host gave, and gets its
	/// end time. The asks that still wait can no longer be answered. A session
	/// that the person settled during the turn settles now, unless a prompt of the
	/// queue follows, which [`next_prompt`](Self::next_prompt) then gives.
	///
	/// A turn that already ended keeps its first end, reason and time. A driver
	/// ends the turn again when its agent exits after the host ended the turn,
	/// as when the host stops (D-0042).
	pub(super) fn end_turn(&self, reason: Option<StopReason>) {
		self.end_running_turn(&mut self.lock(), reason);
	}

	/// Ends the turn of `prompt`, as [`end_turn`](Self::end_turn) does, when it still
	/// runs. The next turn can have started already, and the driver that says the end
	/// does not know of it yet.
	pub(super) fn end_turn_of(&self, prompt: Option<&MessageIdentifier>, reason: Option<StopReason>) {
		let mut state = self.lock();

		if prompt.is_some() && running_prompt(&mut state).as_ref() == prompt {
			self.end_running_turn(&mut state, reason);
		}
	}

	/// Marks the session as settled in the index (D-0069), at once when it does
	/// not work, and otherwise when its turn ends and no prompt of the queue
	/// follows. The agent leaves then. It waits until nothing goes on under it, at
	/// any level, and no report is about to wake it.
	pub(super) fn settle(&self) {
		let mut state = self.lock();

		// Under the lock, so that one that ends now finds the mark.
		if self.has_moving_started() || self.is_about_to_wake(&mut state) {
			self.set_settles_after_turn(&mut state, true);

			return;
		}

		self.settle_now(&mut state);
		drop(state);
	}

	/// Settles the session because the person deleted it, or one above it, as
	/// [`settle`](Self::settle) does but whatever goes on under it. No report wakes it
	/// any more, and what other sessions wrote to it goes, because they are deleted
	/// too.
	pub(super) fn settle_deleted(&self) {
		let mut state = self.lock();

		state.standing = Standing::Deleted;
		self.drop_prompts_of_sessions(&mut state);
		self.find_reports(&mut state);
		self.settle_now(&mut state);
		drop(state);
	}

	/// Makes a settled session active again (T-0146). A session that settles
	/// when its turn ends no longer does.
	pub(super) fn bring_back(&self) {
		let mut state = self.lock();

		state.standing = Standing::Kept;
		self.set_settles_after_turn(&mut state, false);

		if state.cache.details().state == SessionState::Settled {
			self.change_state(&mut state, SessionState::Active);
		}

		drop(state);
	}

	/// Whether the agent of the session has nothing more to do, because the
	/// session settled.
	pub(super) fn releases_agent(&self) -> bool {
		return self.lock().releases_agent;
	}

	/// Whether a turn of the session ended since the last call.
	pub(super) fn take_ended_turn(&self) -> bool {
		return std::mem::take(&mut self.lock().ended_turn);
	}

	/// The session needs its agent, also when it is settled.
	pub(super) fn hold_agent(&self) {
		self.lock().releases_agent = false;
	}

	/// The driver asks the person for permission or asks a question. A running
	/// turn waits for the answer.
	pub(super) fn ask(&self, ask: &Ask) {
		let mut state = self.lock();

		state.cache.publish(&ask.update(&self.identifier));
		self.sync_waiting(&mut state);
		drop(state);
	}

	/// A client answers an ask of the agent: `resolve` makes the update that
	/// answers it from the asks of the session, and the record publishes it.
	/// The asks change under the lock of the record, so of two answers to one
	/// ask the first wins, and `resolve` refuses the second.
	///
	/// # Errors
	///
	/// Fails with the error of `resolve`, and publishes nothing then.
	pub(super) fn answer<E>(&self, resolve: impl FnOnce(&Requests) -> Result<Update, E>) -> Result<(), E> {
		let mut state = self.lock();

		let update = resolve(state.cache.content().requests())?;

		state.cache.publish(&update);
		self.sync_waiting(&mut state);
		drop(state);

		return Ok(());
	}

	/// Cancels the asks that wait, for every client, because no answer can
	/// reach the agent any more.
	pub(super) fn cancel_asks(&self) {
		let mut state = self.lock();

		self.cancel_pending(&mut state);
		self.sync_waiting(&mut state);
		drop(state);
	}

	/// Sets the error of the session, or clears it. Publishes nothing when it
	/// does not change.
	pub(super) fn set_error(&self, error: Option<SessionError>) {
		self.show_error(&mut self.lock(), error);
	}

	/// Checks that `value` fits the configuration option `option` that the
	/// driver gave last.
	pub(super) fn check_configuration(
		&self,
		option: &ConfigurationOptionIdentifier,
		value: &ConfigurationOptionValue,
	) -> Result<(), SessionSetConfigurationOptionError> {
		let mut state = self.lock();

		let Some(found) = state.options().iter().find(|known| return known.identifier == *option) else {
			return Err(ConfigurationOptionNotFound { session: self.identifier.clone(), option: option.clone() }.into());
		};

		let fits = match (&found.control, value) {
			(ConfigurationOptionControl::Select(control), ConfigurationOptionValue::Select(value)) => {
				control.choices.iter().any(|choice| return choice.value == value.value)
			}
			(ConfigurationOptionControl::Boolean(_), ConfigurationOptionValue::Boolean(_)) => true,
			_ => false,
		};

		drop(state);

		if !fits {
			return Err(
				ConfigurationOptionValueInvalid { session: self.identifier.clone(), option: option.clone() }.into()
			);
		}

		return Ok(());
	}

	/// The images that a prompt can carry now. `models` are the ones in the list
	/// of the agent.
	///
	/// The session runs on the model that the driver was asked to change to, else
	/// on the current one of its options, else on the one that the person picked
	/// for it.
	///
	/// # Errors
	///
	/// Fails when that model takes none, and when nothing says which model it is.
	pub(super) fn images_taken(&self, models: &[AgentModel]) -> Result<ImageSupport, ImagesNotTaken> {
		return self.images_taken_in(&mut self.lock(), models);
	}

	/// The driver is asked to set `option` to `value`.
	pub(super) fn ask_configuration(&self, option: &ConfigurationOptionIdentifier, value: &ConfigurationOptionValue) {
		let ConfigurationOptionValue::Select(value) = value else {
			return;
		};

		let mut state = self.lock();

		let is_model = state.options().iter().any(|known| {
			return known.identifier == *option && known.category == ConfigurationOptionCategory::Model;
		});

		if is_model {
			state.asked_model = Some(value.value.clone());
		}
	}

	/// The agent ended, and with it a change of the model that it did not make.
	pub(super) fn forget_asked_model(&self) {
		self.lock().asked_model = None;
	}

	/// The current value of each configuration option that the driver gave
	/// last, in the driver's order. An option of a control that the host does
	/// not know is left out.
	pub(super) fn configuration_values(&self) -> Vec<(ConfigurationOptionIdentifier, ConfigurationOptionValue)> {
		let mut state = self.lock();

		return state
			.options()
			.iter()
			.filter_map(|option| {
				let value = match &option.control {
					ConfigurationOptionControl::Select(control) => {
						ConfigurationOptionValue::Select(SelectValue { value: control.current_value.clone() })
					}
					ConfigurationOptionControl::Boolean(control) => {
						ConfigurationOptionValue::Boolean(BooleanValue { value: control.current_value })
					}
					ConfigurationOptionControl::Unknown(_) => return None,
				};

				return Some((option.identifier.clone(), value));
			})
			.collect();
	}

	/// What the agent must start with: what the person picked for the session,
	/// until the driver gave the configuration options. Their values are the
	/// ones that hold from then on, and the agent gets them after its start
	/// (T-0067). An agent that ended before that starts with the pick again, so
	/// that no turn runs in a mode that the person did not pick (T-0152).
	pub(super) fn start_pick(&self) -> SessionPick {
		if self.configuration_values().is_empty() {
			return self.pick.clone();
		}

		return SessionPick::default();
	}

	/// What a session starts with that the agent of this one starts: the model and
	/// the effort that it names, or else those that hold here now, and the permission
	/// mode of this one. `models` are those in the list of the agent.
	///
	/// The effort goes with the model only when the model has it.
	pub(super) fn pick_for_started(
		&self,
		model: Option<String>,
		effort: Option<String>,
		models: &[AgentModel],
	) -> SessionPick {
		let mut state = self.lock();
		let options = state.options();
		let picked = self.pick.model.as_ref();

		let current = |category: &ConfigurationOptionCategory| {
			return options
				.iter()
				.find(|option| return option.category == *category)
				.and_then(|option| {
					return match &option.control {
						ConfigurationOptionControl::Select(control) => Some(control.current_value.clone()),
						_ => None,
					};
				});
		};

		let model = model
			.or_else(|| return current(&ConfigurationOptionCategory::Model))
			.or_else(|| return picked.map(|choice| return choice.model.clone()));

		let mode = current(&ConfigurationOptionCategory::Mode).or_else(|| return self.pick.mode.clone());

		let inherited_effort = current(&ConfigurationOptionCategory::ThinkingLevel)
			.or_else(|| return picked.and_then(|choice| return choice.effort.clone()));

		drop(state);

		let Some(model) = model else {
			return SessionPick { model: None, mode };
		};

		let has = |effort: &String| {
			return models.iter().any(|known| {
				return known.value == model && known.efforts.iter().any(|offered| return offered.value == *effort);
			});
		};

		let effort = effort.or_else(|| return inherited_effort.filter(has));

		return SessionPick { model: Some(ModelChoice { model, effort }), mode };
	}

	fn from_cache(
		cache: SessionCache,
		plugin: String,
		folder: PathBuf,
		topic: Topic,
		pick: SessionPick,
		report_marks: ReportMarks,
		storage: &Storage,
	) -> Self {
		return Self {
			identifier: cache.details().identifier.clone(),
			plugin,
			folder,
			topic,
			pick,
			family: Family::default(),
			overview: Overview::default(),
			settings: Arc::clone(&storage.settings),
			state: Mutex::new(RecordState {
				cache,
				asked_model: None,
				sent_now: None,
				goes_on: false,
				releases_agent: false,
				ended_turn: false,
				standing: Standing::Kept,
				report_marks,
				report_notes: ReportNotes::default(),
				wakes: 0,
			}),
		};
	}

	fn end_running_turn(&self, state: &mut RecordState, reason: Option<StopReason>) {
		let content = state.cache.content();

		if content.turn().state == TurnState::Idle {
			return;
		}

		let times = content.extras().turn_times.last().cloned().map(|times| {
			return TurnTimes { ended_at: Some(now()), stop_reason: reason.clone(), ..times };
		});

		self.cancel_pending(state);
		self.publish_turn(state, TurnState::Idle, reason, times);
		self.sync_waiting(state);
		self.follow_turn(state);
		self.note_waiting(state);
		state.ended_turn = true;

		// The session works on when a prompt or a report follows, so no client takes it for done.
		if !state.goes_on {
			self.rest(state);
		}
	}

	fn images_taken_in(&self, state: &mut RecordState, models: &[AgentModel]) -> Result<ImageSupport, ImagesNotTaken> {
		let asked = state.asked_model.clone();
		let options = state.options();

		let model = asked
			.as_deref()
			.or_else(|| return current_model(options))
			.or_else(|| return self.pick.model.as_ref().map(|choice| return choice.model.as_str()));

		let support = model.and_then(|model| return images_taken(model, options, models)).cloned();

		let model = model.map(str::to_owned);
		let agent = state.cache.details().agent.clone();

		return support.ok_or(ImagesNotTaken { agent, model });
	}

	/// Makes the state of the turn and whether the session waits for the
	/// person follow the asks that wait: a running turn waits for an answer
	/// while one waits, and runs again when none does.
	fn sync_waiting(&self, state: &mut RecordState) {
		let content = state.cache.content();
		let waiting = content.requests().pending().next().is_some();

		let turn = match (&content.turn().state, waiting) {
			(TurnState::Running, true) => Some(TurnState::WaitingForAnswer),
			(TurnState::WaitingForAnswer, false) => Some(TurnState::Running),
			_ => None,
		};

		if let Some(turn) = turn {
			let times = content.extras().turn_times.last().cloned();

			self.publish_turn(state, turn, None, times);
		}

		if state.cache.details().waiting_for_person != waiting {
			state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
				waiting_for_person: Some(waiting),
				..self.changed_details()
			}));
		}
	}

	/// Cancels the asks that wait, for every client.
	fn cancel_pending(&self, state: &mut RecordState) {
		for update in state.cache.content().requests().cancellations(&self.identifier) {
			state.cache.publish(&update);
		}
	}

	/// Adds the person's prompt to the transcript, as a message of the host
	/// (D-0080), and starts its turn. A session without a title gets one from the
	/// prompt, until its agent gives another (T-0153). A settled session becomes
	/// active again.
	///
	/// The update of the message takes a prompt and the reports that waited out of
	/// the queue. All of it is one write, so a host that crashes leaves them
	/// waiting, or in the transcript with a turn that was interrupted.
	fn start_turn(&self, state: &mut RecordState, start: TurnStart<'_>) {
		let TurnStart { message, content, images, senders, reported } = start;

		let pause_ends = self.pause_ends_with(state, &message);
		let details = state.cache.details();
		let title = title_for(details, &content);
		let times = TurnTimes { prompt: message.clone(), started_at: now(), ended_at: None, stop_reason: None };

		// The parent heard last that the session did not finish. Whoever goes on with it now, the parent hears how that ends,
		// because it asked for the work.
		let is_of_parent = details
			.parent
			.as_ref()
			.is_some_and(|parent| return senders.iter().any(|sender| return sender.session == *parent));

		let resumes = state.report_notes.told_unfinished && !is_of_parent;
		let asked = is_of_parent || resumes;

		let is_of_person = senders.is_empty();
		let is_wake = senders.iter().any(|sender| return sender.purpose != SenderPurpose::Brief);

		let mut updates = Vec::with_capacity(5);

		updates.extend(pause_ends);

		updates.push(Update::SessionMessage(MessageUpdate {
			session: self.identifier.clone(),
			message: message.clone(),
			role: MessageRole::User,
			content: Some(content),
			senders,
		}));

		if title.is_some() {
			updates.push(Update::SessionDetails(SessionDetailsUpdate { title, ..self.changed_details() }));
		}

		updates.push(self.turn_update(TurnState::Running, None, Some(times)));

		// A session that goes on with its queue works already, and may be about to settle after the last prompt.
		let comes_back = details.state != SessionState::Working;

		if comes_back {
			// A person who writes wants the session back, and a report only finishes what they settled.
			let keeps_mark = !reported.is_empty();

			updates.push(self.state_update(details, SessionState::Working, keeps_mark));
		}

		let asked_turn = asked.then_some(&message);

		state
			.cache
			.publish_together(&updates, Besides { images, asked_turn, reported_turns: reported });

		if asked {
			state.report_notes.resumed = resumes.then(|| return message.clone());
			state.report_notes.told_unfinished = false;
			state.report_marks.asked = Some(message);
		}

		state.releases_agent = false;

		if comes_back {
			state.standing = Standing::Kept;
		}

		if is_of_person {
			state.wakes = 0;
		} else if is_wake {
			state.wakes += 1;
		}
	}

	/// The turn ended and none follows, so the session is active, or settles when
	/// the person asked for it meanwhile and nothing that it started works.
	fn rest(&self, state: &mut RecordState) {
		let settles = self.may_settle(state);

		self.change_state(state, if settles { SessionState::Settled } else { SessionState::Active });
	}

	/// Settles a session without a turn, and marks one with a turn.
	fn settle_now(&self, state: &mut RecordState) {
		if state.cache.details().state == SessionState::Working {
			self.set_settles_after_turn(state, true);

			return;
		}

		if state.cache.details().state != SessionState::Settled {
			self.change_state(state, SessionState::Settled);
		}

		// The session can have settled before, and have an agent for a change of an option.
		state.releases_agent = true;
	}

	fn show_error(&self, state: &mut RecordState, error: Option<SessionError>) {
		if state.cache.details().error == error {
			return;
		}

		state
			.cache
			.publish(&Update::SessionDetails(SessionDetailsUpdate { error: Some(error), ..self.changed_details() }));
	}

	fn publish_turn(
		&self,
		state: &mut RecordState,
		turn: TurnState,
		reason: Option<StopReason>,
		times: Option<TurnTimes>,
	) {
		state.cache.publish(&self.turn_update(turn, reason, times));
	}

	fn change_state(&self, state: &mut RecordState, session_state: SessionState) {
		state.releases_agent = session_state == SessionState::Settled;

		// A session that rests and waits for those that it started still settles after them.
		let keeps_mark = session_state == SessionState::Active;
		let update = self.state_update(state.cache.details(), session_state, keeps_mark);

		state.cache.publish(&update);
	}

	fn turn_update(&self, state: TurnState, stop_reason: Option<StopReason>, times: Option<TurnTimes>) -> Update {
		return Update::SessionTurn(TurnUpdate { session: self.identifier.clone(), state, stop_reason, times });
	}

	/// The update that changes the state of the session. Unless it `keeps_mark`, a
	/// session that was to settle later is so no longer, with the same update.
	fn state_update(&self, details: &Session, state: SessionState, keeps_mark: bool) -> Update {
		let loses_mark = details.settles_after_turn && !keeps_mark;

		return Update::SessionDetails(SessionDetailsUpdate {
			state: Some(state),
			settles_after_turn: loses_mark.then_some(false),
			..self.changed_details()
		});
	}

	/// Marks that the session settles when its turn ends and nothing that it
	/// started works, or takes the mark away. Publishes nothing when it does not change.
	fn set_settles_after_turn(&self, state: &mut RecordState, settles: bool) {
		if state.cache.details().settles_after_turn == settles {
			return;
		}

		state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
			settles_after_turn: Some(settles),
			..self.changed_details()
		}));
	}

	/// An update of the details that only says that the session changed now.
	fn changed_details(&self) -> SessionDetailsUpdate {
		return SessionDetailsUpdate { updated_at: Some(now()), ..SessionDetailsUpdate::new(self.identifier.clone()) };
	}

	fn lock(&self) -> MutexGuard<'_, RecordState> {
		// Each change under the lock is a few publications through the cache,
		// so a panic leaves the state usable.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

/// The prompt of the turn that runs.
fn running_prompt(state: &mut RecordState) -> Option<MessageIdentifier> {
	if state.cache.content().turn().state == TurnState::Idle {
		return None;
	}

	return state.cache.facts().last_turn.as_ref().map(|turn| return turn.prompt.clone());
}

/// Tells the sessions above `record` what an update of it means for them.
fn watcher(record: &Weak<SessionRecord>) -> Watcher {
	let record = record.clone();

	return Box::new(move |update| {
		if let Some(sign) = Sign::of(update)
			&& let Some(record) = record.upgrade()
		{
			record.tell_overviews(sign);
		}
	});
}

/// The topic of a session, whose snapshots `record` takes.
fn session_topic(record: &Weak<SessionRecord>, latest: u64, storage: &Storage) -> Topic {
	let record = record.clone();

	return Topic::with_stored_snapshots(storage.store.retention(), latest, move || {
		return record.upgrade().map(|record| return record.snapshot());
	});
}
