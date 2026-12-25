use super::database::SavedCache;
use super::database::SessionStore;
use super::database::StoreChange;
use super::database::StoredSession;
use super::error::StoreError;
use super::images::StoredImage;
use super::index::SessionIndex;
use super::model::Change;
use super::model::SessionContent;
use super::model::apply_details;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::MessageIdentifier;
use jade_protocol::Session;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionError;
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
/// needs it.
pub struct SessionCache {
	details: Session,
	content: Option<SessionContent>,
	topic: Topic,
	store: Arc<SessionStore>,
	index: Arc<SessionIndex>,
	unsaved: Unsaved,

	/// Whether the last write to the store failed. The session shows the
	/// first failure of a series, and not one error for each update.
	store_failed: bool,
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
}

impl SessionCache {
	/// The cache of a session that enters the index now, with no content.
	/// Adds the session to the store and to the index.
	pub fn create(
		details: Session,
		plugin: &str,
		folder: &Path,
		topic: Topic,
		store: Arc<SessionStore>,
		index: Arc<SessionIndex>,
	) -> Self {
		let stored = StoredSession { details, plugin: plugin.to_owned(), folder: folder.to_path_buf(), sequence: 0 };

		let inserted = store.insert(&stored);
		index.upsert(&stored.details);

		let mut cache = Self {
			details: stored.details,
			content: Some(SessionContent::default()),
			topic,
			store,
			index,
			unsaved: Unsaved::default(),
			store_failed: false,
		};

		if let Err(error) = inserted {
			cache.report(&error);
		}

		return cache;
	}

	/// The cache of a session that the store kept, whose details the index
	/// already has. `topic` goes on from the session's newest sequence number.
	pub fn restore(details: Session, topic: Topic, store: Arc<SessionStore>, index: Arc<SessionIndex>) -> Self {
		return Self { details, content: None, topic, store, index, unsaved: Unsaved::default(), store_failed: false };
	}

	/// The session as the index has it.
	pub const fn details(&self) -> &Session {
		return &self.details;
	}

	/// The content of the session, which loads from the store the first time.
	pub fn content(&mut self) -> &SessionContent {
		return self.load();
	}

	/// Applies an update of the session, publishes it on the topic, and saves
	/// it. An update of the details also changes the index.
	///
	/// The log gets every update. The content is saved with it, except while a
	/// message streams: its chunks are merged into the message, which the
	/// store saves when another update comes.
	pub fn publish(&mut self, update: &Update) {
		self.publish_with_images(update, &[]);
	}

	/// Publishes an update as [`publish`](Self::publish) does, and saves the
	/// images that it names with it.
	pub fn publish_with_images(&mut self, update: &Update, images: &[StoredImage]) {
		let change = match update {
			Update::SessionDetails(details) => {
				apply_details(&mut self.details, details);

				Change::Details
			}
			_ => self.load().apply(update),
		};

		let payload = Payload::from(update);
		let sequence = self.topic.publish(payload.clone());

		self.save(update, change, sequence, payload.text(), images);

		if change == Change::Details {
			self.index.upsert(&self.details);
		}

		if matches!(update, Update::SessionDiff(_)) {
			self.publish_line_counts();
		}
	}

	/// The whole state of the session, and the sequence number of the newest
	/// update that it reflects.
	pub fn snapshot(&mut self) -> Snapshot {
		let details = self.details.clone();
		let payload = self.load().snapshot(details);

		return Snapshot { sequence: self.topic.latest_sequence(), payload };
	}

	/// Publishes the lines that the diffs added and removed, when they differ
	/// from what the details say.
	fn publish_line_counts(&mut self) {
		let lines = self.load().lines();

		if lines.added == self.details.lines_added && lines.removed == self.details.lines_removed {
			return;
		}

		self.publish(&Update::SessionDetails(SessionDetailsUpdate {
			session: self.details.identifier.clone(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at: None,
			lines_added: Some(lines.added),
			lines_removed: Some(lines.removed),
		}));
	}

	fn save(&mut self, update: &Update, change: Change, sequence: u64, text: &str, images: &[StoredImage]) {
		match change {
			Change::Entry(position) => {
				self.unsaved.entries.insert(position);
			}
			Change::Extras => self.unsaved.extras = true,
			Change::Details | Change::Request(_) | Change::Nothing => {}
		}

		// An ask is saved with its update, so the store keeps it after the log
		// drops the update.
		let requests = match (change, &self.content) {
			(Change::Request(position), Some(content)) => content
				.requests()
				.ask(position)
				.map(|ask| return (position, ask))
				.into_iter()
				.collect(),
			_ => Vec::new(),
		};

		let streaming = match update {
			Update::SessionMessageChunk(chunk) => Some(&chunk.message),
			_ => None,
		};

		let continues = streaming.is_some() && streaming == self.unsaved.streaming.as_ref();
		self.unsaved.streaming = streaming.cloned();

		// A content that is not loaded has nothing unsaved, and the log holds
		// updates that it does not reflect yet, so its sequence number stays.
		let cache = match &self.content {
			Some(content) if !continues => Some(SavedCache {
				sequence,
				entries: self
					.unsaved
					.entries
					.iter()
					.filter_map(|&position| return Some((position, content.entry(position)?)))
					.collect(),
				extras: self.unsaved.extras.then(|| return content.extras()),
			}),
			_ => None,
		};

		let saves_cache = cache.is_some();

		let change = StoreChange {
			update: Some((sequence, text)),
			details: (change == Change::Details).then_some(&self.details),
			cache,
			requests,
			images,
		};

		match self.store.write(&self.details.identifier, &change) {
			Ok(()) => {
				self.store_failed = false;

				if saves_cache {
					self.unsaved.entries.clear();
					self.unsaved.extras = false;
				}
			}
			Err(error) => self.report(&error),
		}
	}

	fn load(&mut self) -> &mut SessionContent {
		if self.content.is_none() {
			let content = self.read();
			self.content = Some(content);
		}

		return self.content.get_or_insert_with(SessionContent::default);
	}

	/// Reads the content from the store, applies the updates of the log that
	/// it does not reflect yet, and saves it with them. What ran when the host
	/// stopped no longer runs, and what waited for an answer is cancelled.
	fn read(&mut self) -> SessionContent {
		let stored = match self.store.cache(&self.details.identifier) {
			Ok(stored) => stored,
			Err(error) => {
				self.report(&error);

				return SessionContent::default();
			}
		};

		let mut content = SessionContent::new(stored.transcript, stored.extras, stored.requests);

		// The store has the newest details already, and an update of the log
		// would take them back.
		let mut changes: Vec<Change> = stored.updates.iter().map(|update| return content.apply(update)).collect();
		changes.extend(content.interrupt());

		let mut entries = BTreeSet::new();
		let mut requests = BTreeSet::new();
		let mut extras = false;

		for change in &changes {
			match *change {
				Change::Entry(position) => {
					entries.insert(position);
				}
				Change::Request(position) => {
					requests.insert(position);
				}
				Change::Extras => extras = true,
				Change::Details | Change::Nothing => {}
			}
		}

		if !changes.is_empty() {
			let cache = SavedCache {
				sequence: self.topic.latest_sequence(),
				entries: entries
					.iter()
					.filter_map(|&position| return Some((position, content.entry(position)?)))
					.collect(),
				extras: extras.then(|| return content.extras()),
			};

			let requests = requests
				.iter()
				.filter_map(|&position| return Some((position, content.requests().ask(position)?)))
				.collect();

			let change = StoreChange { cache: Some(cache), requests, ..StoreChange::default() };

			if let Err(error) = self.store.write(&self.details.identifier, &change) {
				self.report(&error);
			}
		}

		return content;
	}

	/// Shows a failure of the store as the error of the session, once for a
	/// series of failures. The session goes on in memory.
	fn report(&mut self, error: &StoreError) {
		if self.store_failed {
			return;
		}

		self.store_failed = true;

		let update = SessionDetailsUpdate {
			session: self.details.identifier.clone(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: Some(Some(SessionError {
				message: format!("the host could not save the session: {error}"),
				standard_error: Vec::new(),
			})),
			updated_at: None,
			lines_added: None,
			lines_removed: None,
		};

		self.publish(&Update::SessionDetails(update));
	}
}
