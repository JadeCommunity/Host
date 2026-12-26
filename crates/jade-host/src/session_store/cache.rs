use super::assignments::Assignment;
use super::assignments::Stage;
use super::database::SavedCache;
use super::database::SessionPick;
use super::database::SessionStore;
use super::database::StoreChange;
use super::database::StoredSession;
use super::error::StoreError;
use super::images::StoredImage;
use super::index::SessionIndex;
use super::model::Change;
use super::model::SessionContent;
use super::model::apply_details;
use super::queue::SavedQueue;
use super::queue::images_of;
use super::requests::Ask;
use crate::event_log::Detail;
use crate::event_log::yes_or_no;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::Cost;
use jade_protocol::ImageIdentifier;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::SenderPurpose;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use jade_protocol::TurnUpdate;
use jade_protocol::Update;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// What the host keeps of one session (D-0041): its details, which the index
/// lists, and its content in the host's session model, with the topic that
/// carries its updates and their copy in the store.
///
/// Its owner keeps it under a lock and publishes every update of the session
/// through it, so the cache, the topic, the index and the store see the
/// updates in one order. A snapshot taken under the same lock matches the
/// newest sequence number of the topic.
///
/// The content of a session that the store kept loads when something first
/// needs it. While the store cannot be read there is none, and nothing but the
/// details of the session can change, because any other write would take the place
/// of what the store has.
pub struct SessionCache {
	details: Session,
	content: Option<SessionContent>,

	/// What stands in for a content that could not be read. It stays empty.
	nothing: SessionContent,

	topic: Topic,
	store: Arc<SessionStore>,
	index: Arc<SessionIndex>,
	unsaved: Unsaved,

	/// Whether the last write to the store failed. The session shows the
	/// first failure of a series, and not one error for each update.
	store_failed: bool,

	/// Whether the last read of the content failed. The log of the host has the first
	/// failure of a series.
	read_failed: bool,

	facts: SessionFacts,

	/// Gets each update after it is published.
	watcher: Option<Watcher>,
}

/// Gets the updates of a session, under the locks that its cache is under.
pub type Watcher = Box<dyn Fn(&Update) + Send + Sync>;

/// What an overview of many sessions shows of one, without its content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFacts {
	/// What the session cost so far.
	pub cost: Option<Cost>,

	/// The turn that runs, or the last one.
	pub last_turn: Option<TurnTimes>,
}

impl SessionFacts {
	fn apply(&mut self, update: &Update) {
		match update {
			Update::SessionUsage(usage) => self.cost.clone_from(&usage.usage.cost),
			Update::SessionTurn(turn) if turn.times.is_some() => self.last_turn.clone_from(&turn.times),
			_ => {}
		}
	}
}

/// What changed in the content since the store last saved it.
#[derive(Debug, Default)]
struct Unsaved {
	entries: BTreeSet<usize>,
	extras: bool,

	/// The message that the last update streamed a chunk of. Its next chunks
	/// go to the log, and the store saves the merged message when another
	/// update comes.
	streaming: Option<MessageIdentifier>,

	/// Whether the queue changed.
	queue: bool,

	/// The prompts of the queue whose content changed.
	queued_prompts: BTreeSet<MessageIdentifier>,

	/// The images of prompts that the person removed.
	dropped_images: BTreeSet<ImageIdentifier>,

	/// The work of the parent that turns belong to, oldest first.
	assigned: Vec<Assignment>,

	/// What this session heard of the work of those that it started, oldest first.
	told: Vec<(SessionIdentifier, Assignment)>,
}

impl Unsaved {
	fn add(&mut self, change: Change) {
		match change {
			Change::Entry(position) => {
				self.entries.insert(position);
			}
			Change::Extras => self.extras = true,
			Change::Queue => self.queue = true,
			Change::Taken(position) => {
				self.entries.insert(position);
				self.queue = true;
			}
			// The details and the asks are saved with their update.
			Change::Details | Change::Request(_) | Change::Nothing => {}
		}
	}

	/// The parts of `content` that are not saved, which reflect the updates up to
	/// `sequence`.
	fn cache<'content>(&self, content: &'content SessionContent, sequence: u64) -> SavedCache<'content> {
		return SavedCache {
			sequence,
			entries: self
				.entries
				.iter()
				.filter_map(|&position| return Some((position, content.entry(position)?)))
				.collect(),
			extras: self.extras.then(|| return content.extras()),
		};
	}

	/// The queue of `content`, when the store does not hold the same.
	fn queue<'saved>(&'saved self, content: &'saved SessionContent) -> Option<SavedQueue<'saved>> {
		return self.queue.then(|| {
			return SavedQueue {
				queue: content.queue(),
				changed: &self.queued_prompts,
				dropped_images: &self.dropped_images,
			};
		});
	}
}

/// What a write saves besides its updates.
#[derive(Debug, Clone, Copy, Default)]
pub struct Besides<'a> {
	/// The images that the updates name.
	pub images: &'a [StoredImage],

	/// The work of the parent that the turn that starts belongs to.
	pub assigned: Option<&'a Assignment>,

	/// The started sessions whose reports the updates have, each with the work that
	/// they tell about.
	pub told: &'a [(SessionIdentifier, Assignment)],
}

/// An update that the topic has, and what it changed.
struct Published<'a> {
	update: &'a Update,
	change: Change,
	sequence: u64,
	payload: Payload,
}

impl SessionCache {
	/// The cache of a session that enters the index now, with no content.
	/// Adds the session to the store and to the index.
	pub fn create(
		details: Session,
		plugin: &str,
		folder: &Path,
		pick: &SessionPick,
		topic: Topic,
		store: Arc<SessionStore>,
		index: Arc<SessionIndex>,
	) -> Self {
		let stored = StoredSession {
			details,
			plugin: plugin.to_owned(),
			folder: folder.to_path_buf(),
			sequence: 0,
			pick: pick.clone(),
			assignments: Vec::new(),
			facts: SessionFacts::default(),
		};

		let inserted = store.insert(&stored);
		index.upsert(&stored.details);

		let mut cache = Self {
			details: stored.details,
			content: Some(SessionContent::default()),
			nothing: SessionContent::default(),
			topic,
			store,
			index,
			unsaved: Unsaved::default(),
			store_failed: false,
			read_failed: false,
			facts: SessionFacts::default(),
			watcher: None,
		};

		if let Err(error) = inserted {
			cache.report(&error);
		}

		return cache;
	}

	/// The cache of a session that the store kept, whose details the index
	/// already has. `topic` goes on from the session's newest sequence number.
	pub fn restore(
		details: Session,
		facts: SessionFacts,
		topic: Topic,
		store: Arc<SessionStore>,
		index: Arc<SessionIndex>,
	) -> Self {
		return Self {
			details,
			content: None,
			nothing: SessionContent::default(),
			topic,
			store,
			index,
			unsaved: Unsaved::default(),
			store_failed: false,
			read_failed: false,
			facts,
			watcher: None,
		};
	}

	/// Gives `watcher` each update from now on.
	#[must_use]
	pub fn watched_by(mut self, watcher: Watcher) -> Self {
		self.watcher = Some(watcher);

		return self;
	}

	/// The session as the index has it.
	pub const fn details(&self) -> &Session {
		return &self.details;
	}

	/// Reads the content of the session from the store, unless that worked before.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read. The next call tries again.
	pub fn load(&mut self) -> Result<(), StoreError> {
		return self.loaded().map(drop);
	}

	/// The content of the session, which loads from the store the first time. It is
	/// empty while the store cannot be read, so whoever shows it or decides something
	/// for the person calls [`load`](Self::load) before.
	pub fn content(&mut self) -> &SessionContent {
		let _ = self.load();

		return self.content.as_ref().unwrap_or(&self.nothing);
	}

	/// What an overview shows of the session. It is there without the content.
	pub const fn facts(&self) -> &SessionFacts {
		return &self.facts;
	}

	/// The content of the session when something loaded it since the host started.
	/// Until then no turn runs, nothing waits for an answer, and a queue with
	/// something in it is paused.
	pub const fn loaded_content(&self) -> Option<&SessionContent> {
		return self.content.as_ref();
	}

	/// Applies an update of the session, publishes it on the topic, and saves
	/// it. An update of the details also changes the index.
	///
	/// The log gets every update. The content is saved with it, except while a
	/// message streams: its chunks are merged into the message, which the
	/// store saves when another update comes.
	pub fn publish(&mut self, update: &Update) {
		self.publish_together(std::slice::from_ref(update), Besides::default());
	}

	/// Publishes updates as [`publish`](Self::publish) does, one after the other,
	/// and saves them in one write with what comes besides them. A host that crashes
	/// leaves all of it or nothing.
	///
	/// Does nothing when they change a content that cannot be read. No agent runs such
	/// a session, so what comes is about its queue, which stays as the store has it.
	pub fn publish_together(&mut self, updates: &[Update], besides: Besides<'_>) {
		let changes_content = updates.iter().any(|update| return !matches!(update, Update::SessionDetails(_)));

		if changes_content && self.load().is_err() {
			return;
		}

		self.log(updates, besides);

		let mut published = Vec::with_capacity(updates.len());

		for update in updates {
			self.facts.apply(update);

			let change = self.apply(update);

			let payload = Payload::from(update);
			let sequence = self.topic.publish(payload.clone());

			published.push(Published { update, change, sequence, payload });
		}

		self.save(&published, besides);

		if let Some(watcher) = &self.watcher {
			updates.iter().for_each(watcher);
		}

		if published.iter().any(|published| return published.change == Change::Details) {
			self.index.upsert(&self.details);
		}

		if updates.iter().any(|update| return matches!(update, Update::SessionDiff(_))) {
			self.publish_line_counts();
		}

		if published
			.iter()
			.any(|published| return matches!(published.change, Change::Queue | Change::Taken(_)))
		{
			self.publish_queue_pause();
		}
	}

	/// The whole state of the session, and the sequence number of the newest
	/// update that it reflects.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn snapshot(&mut self) -> Result<Snapshot, StoreError> {
		let details = self.details.clone();
		let payload = self.loaded()?.snapshot(details);

		return Ok(Snapshot { sequence: self.topic.latest_sequence(), payload });
	}

	/// The bytes of an image of the transcript or of the queue.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn image(&self, image: &ImageIdentifier) -> Result<Option<StoredImage>, StoreError> {
		return self.store.image(&self.details.identifier, image);
	}

	fn apply(&mut self, update: &Update) -> Change {
		if let Update::SessionDetails(details) = update {
			apply_details(&mut self.details, details);

			return Change::Details;
		}

		let Some(content) = &mut self.content else {
			return Change::Nothing;
		};

		if !matches!(update, Update::SessionQueuedPrompt(_) | Update::SessionQueue(_)) {
			return content.apply(update);
		}

		// The images that the queue no longer names go with the next write.
		let before = images_of(content.queue());
		let change = content.apply(update);
		let after = images_of(content.queue());

		self.unsaved.dropped_images.extend(before.difference(&after).cloned());

		if let Update::SessionQueuedPrompt(prompt) = update {
			self.unsaved.queued_prompts.insert(prompt.message.clone());
		}

		return change;
	}

	/// Publishes the lines that the diffs added and removed, when they differ
	/// from what the details say.
	fn publish_line_counts(&mut self) {
		let lines = self.content().lines();

		if lines.added == self.details.lines_added && lines.removed == self.details.lines_removed {
			return;
		}

		self.publish(&Update::SessionDetails(SessionDetailsUpdate {
			lines_added: Some(lines.added),
			lines_removed: Some(lines.removed),
			..SessionDetailsUpdate::new(self.details.identifier.clone())
		}));
	}

	/// Publishes whether the queue is paused, and by the brake, when that differs
	/// from what the details say.
	fn publish_queue_pause(&mut self) {
		let paused = &self.content().queue().paused;
		let is_paused = paused.is_some();
		let woken_too_often = *paused == Some(QueuePause::WokenTooOften);
		let reason = paused
			.as_ref()
			.map(|paused| return Detail::known(QueuePause::KNOWN, paused.as_str()));

		if (is_paused, woken_too_often) == (self.details.queue_paused, self.details.woken_too_often) {
			return;
		}

		match reason {
			Some(reason) => self.write_event("queue-paused", &[("reason", reason)]),
			None => self.write_event("queue-goes-on", &[]),
		}

		self.publish(&Update::SessionDetails(SessionDetailsUpdate {
			queue_paused: Some(is_paused),
			woken_too_often: Some(woken_too_often),
			..SessionDetailsUpdate::new(self.details.identifier.clone())
		}));
	}

	/// Saves what this session heard of the work of others, or that it does not want to
	/// hear of it.
	pub fn save_told(&mut self, told: &[(SessionIdentifier, Assignment)]) {
		self.log_told(told);
		self.unsaved.told.extend_from_slice(told);

		let change = StoreChange { told: &self.unsaved.told, ..StoreChange::default() };

		match self.store.write(&self.details.identifier, &change) {
			Ok(()) => self.unsaved.told.clear(),
			Err(error) => self.report(&error),
		}
	}

	/// Writes `event` of this session to the log of the host.
	pub fn write_event(&self, event: &'static str, details: &[(&'static str, Detail<'_>)]) {
		let session = ("session", Detail::Session(&self.details.identifier));

		self.store.events().write(event, &[&[session], details].concat());
	}

	/// Writes what `updates` decide, before they are applied: which turn starts or ends,
	/// and which work of a parent begins or is told. Most updates decide nothing.
	fn log(&self, updates: &[Update], besides: Besides<'_>) {
		for update in updates {
			let Update::SessionTurn(TurnUpdate { state, stop_reason, times: Some(times), .. }) = update else {
				continue;
			};

			let turn = ("turn", Detail::Turn(&times.prompt));

			if *state == TurnState::Idle {
				let reason = stop_reason.as_ref().map_or(Detail::Word("none"), |reason| {
					return Detail::known(StopReason::KNOWN, reason.as_str());
				});

				self.write_event("turn-ended", &[turn, ("reason", reason)]);
			} else if self
				.facts
				.last_turn
				.as_ref()
				.is_none_or(|last| return last.prompt != times.prompt)
			{
				self.write_event("turn-started", &[turn, ("by", writer_of(updates))]);
			}
		}

		if let Some(work) = besides.assigned {
			let event = if work.first_turn == work.last_turn { "work-asked" } else { "work-goes-on" };

			self.write_event(event, &[("work", Detail::Turn(&work.first_turn)), ("resumed", yes_or_no(work.resumed))]);
		}

		self.log_told(besides.told);
	}

	fn log_told(&self, told: &[(SessionIdentifier, Assignment)]) {
		for (started, work) in told {
			let event = if work.stage == Stage::Overdue { "work-overdue" } else { "work-told" };

			self.write_event(
				event,
				&[
					("from", Detail::Session(started)),
					("work", Detail::Turn(&work.first_turn)),
					("stage", Detail::Word(work.stage.as_str())),
				],
			);
		}
	}

	fn save(&mut self, published: &[Published<'_>], besides: Besides<'_>) {
		let mut requests = BTreeSet::new();
		let mut streams_on = true;

		for Published { update, change, .. } in published {
			self.unsaved.add(*change);

			if let Change::Request(position) = change {
				requests.insert(*position);
			}

			let streaming = match update {
				Update::SessionMessageChunk(chunk) => Some(&chunk.message),
				_ => None,
			};

			streams_on &= streaming.is_some() && streaming == self.unsaved.streaming.as_ref();
			self.unsaved.streaming = streaming.cloned();
		}

		self.unsaved.assigned.extend(besides.assigned.cloned());
		self.unsaved.told.extend_from_slice(besides.told);

		let sequence = published.last().map_or_default(|published| return published.sequence);

		// A content that is not loaded has nothing unsaved, and the log holds
		// updates that it does not reflect yet, so its sequence number stays.
		let cache = match &self.content {
			Some(content) if !streams_on => Some(self.unsaved.cache(content, sequence)),
			_ => None,
		};

		let saves_cache = cache.is_some();

		let change = StoreChange {
			updates: published
				.iter()
				.map(|published| return (published.sequence, published.payload.text()))
				.collect(),
			details: published
				.iter()
				.any(|published| return published.change == Change::Details)
				.then_some(&self.details),
			cache,
			// An ask is saved with its update, so the store keeps it after the log drops the update.
			requests: self
				.content
				.as_ref()
				.map_or_default(|content| return asks_at(content, &requests)),
			images: besides.images,
			assigned: &self.unsaved.assigned,
			told: &self.unsaved.told,
			queue: self.content.as_ref().and_then(|content| return self.unsaved.queue(content)),
		};

		match self.store.write(&self.details.identifier, &change) {
			Ok(()) => {
				if std::mem::take(&mut self.store_failed) {
					self.write_event("write-works", &[]);
				}

				self.unsaved.queue = false;
				self.unsaved.queued_prompts.clear();
				self.unsaved.dropped_images.clear();
				self.unsaved.assigned.clear();
				self.unsaved.told.clear();

				if saves_cache {
					self.unsaved.entries.clear();
					self.unsaved.extras = false;
				}
			}
			Err(error) => self.report(&error),
		}
	}

	fn loaded(&mut self) -> Result<&mut SessionContent, StoreError> {
		let content = match self.content.take() {
			Some(content) => content,
			None => self.read().map_err(|source| {
				if !std::mem::replace(&mut self.read_failed, true) {
					self.write_event("read-failed", &[("code", Detail::Number(source.code().into()))]);
				}

				let Session { identifier, title, .. } = &self.details;

				return StoreError::UnreadSession {
					title: title.clone().unwrap_or_else(|| return identifier.to_string()),
					source: Box::new(source),
				};
			})?,
		};

		self.read_failed = false;

		return Ok(self.content.insert(content));
	}

	/// Reads the content from the store, applies the updates of the log that
	/// it does not reflect yet, and saves it with them. What ran when the host
	/// stopped no longer runs, and what waited for an answer is cancelled.
	fn read(&mut self) -> Result<SessionContent, StoreError> {
		let stored = self.store.cache(&self.details.identifier)?;

		let queue = PromptQueue { prompts: stored.queue, reports: stored.reports, ..PromptQueue::default() };
		let mut content = SessionContent::new(stored.transcript, stored.extras, stored.requests, queue);

		// The store has the newest details already, and an update of the log
		// would take them back.
		let mut changes: Vec<Change> = stored.updates.iter().map(|update| return content.apply(update)).collect();
		changes.extend(content.interrupt());

		if !changes.is_empty() {
			let mut requests = BTreeSet::new();

			for change in changes {
				self.unsaved.add(change);

				if let Change::Request(position) = change {
					requests.insert(position);
				}
			}

			let cache = self.unsaved.cache(&content, self.topic.latest_sequence());

			let requests = asks_at(&content, &requests);
			let change = StoreChange { cache: Some(cache), requests, ..StoreChange::default() };

			match self.store.write(&self.details.identifier, &change) {
				Ok(()) => {
					self.unsaved.entries.clear();
					self.unsaved.extras = false;
				}
				// The next write has them, and lets the log go that they came from.
				Err(error) => self.report(&error),
			}
		}

		return Ok(content);
	}

	/// Shows a failure of the store as the error of the session, once for a
	/// series of failures. The session goes on in memory.
	fn report(&mut self, error: &StoreError) {
		if self.store_failed {
			return;
		}

		self.store_failed = true;
		self.write_event("write-failed", &[("code", Detail::Number(error.code().into()))]);

		let error = SessionError::new(format!("the host could not save the session: {error}"));

		self.publish(&Update::SessionDetails(SessionDetailsUpdate {
			error: Some(Some(error)),
			..SessionDetailsUpdate::new(self.details.identifier.clone())
		}));
	}
}

/// Who wrote the message among `updates`, which starts a turn.
fn writer_of(updates: &[Update]) -> Detail<'static> {
	let senders = updates.iter().find_map(|update| {
		return match update {
			Update::SessionMessage(message) => Some(&message.senders),
			_ => None,
		};
	});

	return senders
		.and_then(|senders| return senders.first())
		.map_or(Detail::Word("person"), |sender| {
			return Detail::known(SenderPurpose::KNOWN, sender.purpose.as_str());
		});
}

/// The asks at `positions` of the asks of the session, each with its position.
fn asks_at<'content>(content: &'content SessionContent, positions: &BTreeSet<usize>) -> Vec<(usize, &'content Ask)> {
	return positions
		.iter()
		.filter_map(|&position| return Some((position, content.requests().ask(position)?)))
		.collect();
}
