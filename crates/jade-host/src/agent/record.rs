use super::identifier::now;
use super::identifier::random_identifier;
use super::prompt::CheckedPrompt;
use super::thought::keep_times;
use super::thought::time_piece;
use super::title::is_blank;
use super::title::title_for;
use crate::session_store::Ask;
use crate::session_store::Requests;
use crate::session_store::SessionCache;
use crate::session_store::SessionIndex;
use crate::session_store::SessionStore;
use crate::session_store::StoredSession;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::AgentModel;
use jade_protocol::BooleanValue;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::ImageSupport;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageUpdate;
use jade_protocol::ModelChoice;
use jade_protocol::Plan;
use jade_protocol::SelectValue;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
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
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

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
	state: Mutex<RecordState>,

	/// Held while an agent starts for the session, so that two clients that
	/// open it at once start one agent.
	pub starting: tokio::sync::Mutex<()>,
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
			);

			return Self::from_cache(cache, plugin, folder, topic, pick);
		});
	}

	/// A session that the store kept. Its topic goes on from its newest
	/// sequence number, and its transcript loads when something needs it.
	pub(super) fn restore(stored: StoredSession, storage: &Storage) -> Arc<Self> {
		return Arc::new_cyclic(|record| {
			let topic = session_topic(record, stored.sequence, storage);

			let cache = SessionCache::restore(
				stored.details,
				topic.clone(),
				Arc::clone(&storage.store),
				Arc::clone(&storage.index),
			);

			return Self::from_cache(cache, stored.plugin, stored.folder, topic, SessionPick::default());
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

	/// The whole state of the session, with the sequence number of the newest
	/// update that it reflects.
	pub(super) fn snapshot(&self) -> Snapshot {
		return self.lock().cache.snapshot();
	}

	/// Keeps what the host needs from an update of the driver, then publishes
	/// it.
	///
	/// From the details, the host takes the agent's session and the title. The
	/// state of the session, its error, whether it waits for the person and
	/// whether it settles after its turn are the host's own. A blank title says
	/// that the agent has none, so the session keeps the title it has (T-0153).
	///
	/// The thoughts of a message get the times that the host saw (T-0181).
	pub(super) fn apply_driver_update(&self, mut update: Update) {
		let mut state = self.lock();

		match &mut update {
			Update::SessionDetails(details) => {
				let update = SessionDetailsUpdate {
					agent_session: details.agent_session.clone(),
					title: details.title.clone().filter(|title| return !is_blank(title)),
					updated_at: Some(details.updated_at.unwrap_or_else(now)),
					lines_added: None,
					lines_removed: None,
					..self.empty_details()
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

	/// Adds the person's prompt to the transcript, as a message of the host
	/// (D-0080), and returns its identifier. A session without a title gets one
	/// from the prompt, until its agent gives another (T-0153).
	pub(super) fn add_prompt(&self, prompt: &CheckedPrompt) -> MessageIdentifier {
		let message = MessageIdentifier::new(random_identifier());

		let mut state = self.lock();
		let title = title_for(state.cache.details(), &prompt.content);

		let update = Update::SessionMessage(MessageUpdate {
			session: self.identifier.clone(),
			message: message.clone(),
			role: MessageRole::User,
			content: Some(prompt.content.clone()),
		});

		state.cache.publish_with_images(&update, &prompt.images);

		if title.is_some() {
			state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
				title,
				updated_at: Some(now()),
				..self.empty_details()
			}));
		}

		drop(state);

		return message;
	}

	/// A turn starts with the person's message `prompt`. A settled session
	/// becomes active again.
	pub(super) fn start_turn(&self, prompt: &MessageIdentifier) {
		let mut state = self.lock();
		let times = TurnTimes { prompt: prompt.clone(), started_at: now(), ended_at: None };

		self.publish_turn(&mut state, TurnState::Running, None, Some(times));
		self.change_state(&mut state, SessionState::Working);
		drop(state);
	}

	/// The turn ends, with the reason the agent or the host gave, and gets its
	/// end time. The asks that still wait can no longer be answered. A session
	/// that the person settled during the turn settles now.
	///
	/// A turn that already ended keeps its first end, reason and time. A driver
	/// ends the turn again when its agent exits after the host ended the turn,
	/// as when the host stops (D-0042).
	pub(super) fn end_turn(&self, reason: Option<StopReason>) {
		let mut state = self.lock();
		let content = state.cache.content();

		if content.turn().state == TurnState::Idle {
			return;
		}

		let times = content.extras().turn_times.last().cloned().map(|times| {
			return TurnTimes { ended_at: Some(now()), ..times };
		});

		self.cancel_pending(&mut state);
		self.publish_turn(&mut state, TurnState::Idle, reason, times);
		self.sync_waiting(&mut state);

		let session_state = state_after_turn(state.cache.details().settles_after_turn);

		self.change_state(&mut state, session_state);
		drop(state);
	}

	/// Marks the session as settled in the index (D-0069), at once when no
	/// turn runs, and when the turn ends otherwise.
	pub(super) fn settle(&self) {
		let mut state = self.lock();

		if state.cache.content().turn().state != TurnState::Idle {
			self.set_settles_after_turn(&mut state, true);

			return;
		}

		if state.cache.details().state != SessionState::Settled {
			self.change_state(&mut state, SessionState::Settled);
		}

		drop(state);
	}

	/// Makes a settled session active again (T-0146). A session that settles
	/// when its turn ends no longer does.
	pub(super) fn bring_back(&self) {
		let mut state = self.lock();

		self.set_settles_after_turn(&mut state, false);

		if state.cache.details().state == SessionState::Settled {
			self.change_state(&mut state, SessionState::Active);
		}

		drop(state);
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
		let mut state = self.lock();

		if state.cache.details().error == error {
			return;
		}

		state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
			error: Some(error),
			updated_at: Some(now()),
			lines_added: None,
			lines_removed: None,
			..self.empty_details()
		}));

		drop(state);
	}

	/// Checks that `value` fits the configuration option `option` that the
	/// driver gave last.
	pub(super) fn check_configuration(
		&self,
		option: &ConfigurationOptionIdentifier,
		value: &ConfigurationOptionValue,
	) -> Result<(), SessionSetConfigurationOptionError> {
		let mut state = self.lock();

		let Some(found) = state
			.cache
			.content()
			.extras()
			.configuration_options
			.iter()
			.find(|known| return known.identifier == *option)
		else {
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
		let mut state = self.lock();
		let asked = state.asked_model.clone();
		let options = state.options();

		let model = asked
			.as_deref()
			.or_else(|| return current_model(options))
			.or_else(|| return self.pick.model.as_ref().map(|choice| return choice.model.as_str()));

		let support = model.and_then(|model| return images_taken(model, options, models)).cloned();

		let model = model.map(str::to_owned);
		let agent = state.cache.details().agent.clone();
		drop(state);

		return support.ok_or(ImagesNotTaken { agent, model });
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
			.cache
			.content()
			.extras()
			.configuration_options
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

	fn from_cache(cache: SessionCache, plugin: String, folder: PathBuf, topic: Topic, pick: SessionPick) -> Self {
		return Self {
			identifier: cache.details().identifier.clone(),
			plugin,
			folder,
			topic,
			pick,
			state: Mutex::new(RecordState { cache, asked_model: None }),
			starting: tokio::sync::Mutex::new(()),
		};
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
				updated_at: Some(now()),
				lines_added: None,
				lines_removed: None,
				..self.empty_details()
			}));
		}
	}

	/// Cancels the asks that wait, for every client.
	fn cancel_pending(&self, state: &mut RecordState) {
		for update in state.cache.content().requests().cancellations(&self.identifier) {
			state.cache.publish(&update);
		}
	}

	fn publish_turn(
		&self,
		state: &mut RecordState,
		turn: TurnState,
		reason: Option<StopReason>,
		times: Option<TurnTimes>,
	) {
		state.cache.publish(&Update::SessionTurn(TurnUpdate {
			session: self.identifier.clone(),
			state: turn,
			stop_reason: reason,
			times,
		}));
	}

	/// Changes the state of the session. A session that was to settle after its
	/// turn has done so, or a new turn runs, so the mark goes with the same
	/// update.
	fn change_state(&self, state: &mut RecordState, session_state: SessionState) {
		let marked = state.cache.details().settles_after_turn;

		state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
			state: Some(session_state),
			settles_after_turn: marked.then_some(false),
			updated_at: Some(now()),
			lines_added: None,
			lines_removed: None,
			..self.empty_details()
		}));
	}

	/// Marks that the session settles when its turn ends, or takes the mark
	/// away. Publishes nothing when it does not change.
	fn set_settles_after_turn(&self, state: &mut RecordState, settles: bool) {
		if state.cache.details().settles_after_turn == settles {
			return;
		}

		state.cache.publish(&Update::SessionDetails(SessionDetailsUpdate {
			settles_after_turn: Some(settles),
			updated_at: Some(now()),
			..self.empty_details()
		}));
	}

	fn empty_details(&self) -> SessionDetailsUpdate {
		return SessionDetailsUpdate {
			session: self.identifier.clone(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
		};
	}

	fn lock(&self) -> MutexGuard<'_, RecordState> {
		// Each change under the lock is a few publications through the cache,
		// so a panic leaves the state usable.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

/// The state of a session whose turn ended: settled when the person settled it
/// during the turn, and active otherwise.
const fn state_after_turn(settles: bool) -> SessionState {
	if settles {
		return SessionState::Settled;
	}

	return SessionState::Active;
}

/// The topic of a session, whose snapshots `record` takes.
fn session_topic(record: &Weak<SessionRecord>, latest: u64, storage: &Storage) -> Topic {
	let record = record.clone();

	return Topic::with_snapshots(storage.store.retention(), latest, move || {
		return record.upgrade().map(|record| return record.snapshot());
	});
}
