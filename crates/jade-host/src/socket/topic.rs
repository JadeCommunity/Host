use super::payload::Payload;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use tokio::sync::watch;

/// How many updates a topic keeps for clients that reconnect.
pub const DEFAULT_RETENTION: usize = 1024;

/// One update of a topic.
#[derive(Debug, Clone)]
pub(super) struct Update {
	pub sequence: u64,
	pub payload: Payload,
}

/// Why a subscription cannot start from the sequence number the client gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StartFailure {
	/// The topic dropped updates that the client has not seen.
	BehindRetention { oldest: u64 },

	/// The client saw a sequence number that the topic never reached, as
	/// after the host lost its state.
	AheadOfTopic { latest: u64 },

	/// What the topic publishes is gone, so no snapshot can be taken.
	Dropped,

	/// The host could not read what the topic publishes. The text says why, and
	/// a later subscription can work.
	Unreadable(String),
}

/// Why a subscription stopped getting updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndReason {
	/// The subscriber fell behind the topic's retention.
	Behind,

	/// The topic no longer exists.
	Dropped,
}

/// The whole state behind a topic, as one update, and the sequence number of
/// the newest update that it reflects (D-0083).
#[derive(Debug, Clone)]
pub struct Snapshot {
	pub sequence: u64,
	pub payload: Payload,
}

/// Why a topic has no snapshot of what it publishes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SnapshotFailure {
	Gone,
	Unreadable(String),
}

impl From<SnapshotFailure> for StartFailure {
	fn from(failure: SnapshotFailure) -> Self {
		return match failure {
			SnapshotFailure::Gone => Self::Dropped,
			SnapshotFailure::Unreadable(reason) => Self::Unreadable(reason),
		};
	}
}

impl From<SnapshotFailure> for EndReason {
	fn from(failure: SnapshotFailure) -> Self {
		return match failure {
			SnapshotFailure::Gone => Self::Dropped,
			// The client subscribes again, and hears why that fails.
			SnapshotFailure::Unreadable(_) => Self::Behind,
		};
	}
}

/// Takes a snapshot of what a topic publishes.
///
/// The owner of the topic publishes under a lock of its own, and takes the
/// snapshot and the topic's newest sequence number under that lock too, so no
/// update falls between the snapshot and its sequence number.
type SnapshotSource = Box<dyn Fn() -> Result<Snapshot, SnapshotFailure> + Send + Sync>;

/// A stream of updates that the host publishes to every subscriber
/// (D-0041).
///
/// Every update gets the next sequence number of the topic, starting at 1. The
/// topic keeps the most recent updates, so a client that reconnects with the
/// last sequence number it saw gets what it missed. It is cheap to clone, and
/// every clone is the same topic.
///
/// A topic with snapshots (D-0083) starts a subscription that gives no
/// sequence number with a snapshot, and sends one in place of the updates
/// that a subscriber missed and the topic no longer keeps. A topic without
/// them refuses such a subscriber, or closes its subscription.
#[derive(Debug, Clone)]
pub struct Topic {
	shared: Arc<Shared>,
}

struct Shared {
	state: Mutex<State>,
	latest: watch::Sender<u64>,
	snapshots: Option<SnapshotSource>,
}

impl fmt::Debug for Shared {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return formatter
			.debug_struct("Shared")
			.field("state", &self.state)
			.field("snapshots", &self.snapshots.is_some())
			.finish_non_exhaustive();
	}
}

#[derive(Debug)]
struct State {
	updates: VecDeque<Update>,
	retention: usize,
	latest: u64,
}

impl State {
	/// The updates after `delivered`, or `None` when some of them are gone.
	fn after(&self, delivered: u64) -> Option<Vec<Update>> {
		let mut updates = self.updates.iter().skip_while(|update| update.sequence <= delivered).peekable();

		if updates.peek().is_some_and(|first| first.sequence > delivered + 1) {
			return None;
		}

		if updates.peek().is_none() && delivered < self.latest {
			return None;
		}

		return Some(updates.cloned().collect());
	}

	fn oldest(&self) -> u64 {
		return self.updates.front().map_or(self.latest + 1, |update| update.sequence);
	}
}

impl Topic {
	/// A topic that keeps the last `retention` updates, and at least one.
	#[must_use]
	pub fn with_retention(retention: usize) -> Self {
		return Self::build(retention, 0, None);
	}

	/// A topic with snapshots that `source` takes, whose next update gets the
	/// sequence number after `latest`, as for a session that the host kept
	/// across a restart. Its log starts empty. The source returns nothing when what
	/// the topic publishes is gone.
	pub(crate) fn with_snapshots<F>(retention: usize, latest: u64, source: F) -> Self
	where
		F: Fn() -> Option<Snapshot> + Send + Sync + 'static,
	{
		return Self::build(retention, latest, Some(Box::new(move || return source().ok_or(SnapshotFailure::Gone))));
	}

	/// A topic as [`with_snapshots`](Self::with_snapshots) makes one, whose snapshots
	/// come from the database. While it cannot be read, a subscription that needs one
	/// fails with the error of the source, and the next one tries again.
	pub(crate) fn with_stored_snapshots<F, E>(retention: usize, latest: u64, source: F) -> Self
	where
		F: Fn() -> Option<Result<Snapshot, E>> + Send + Sync + 'static,
		E: fmt::Display,
	{
		return Self::build(
			retention,
			latest,
			Some(Box::new(move || {
				return source()
					.ok_or(SnapshotFailure::Gone)?
					.map_err(|error| return SnapshotFailure::Unreadable(error.to_string()));
			})),
		);
	}

	/// Publishes an update to the subscribers, and returns its sequence number.
	// The sequence number is a convenience, so ignoring it is fine.
	#[allow(clippy::must_use_candidate)]
	pub fn publish(&self, payload: impl Into<Payload>) -> u64 {
		let payload = payload.into();
		let mut state = self.lock();

		state.latest += 1;
		let sequence = state.latest;

		if state.updates.len() == state.retention {
			state.updates.pop_front();
		}

		state.updates.push_back(Update { sequence, payload });

		// Still under the lock, so subscribers see the sequence numbers in
		// the order of the log.
		self.shared.latest.send_replace(sequence);
		drop(state);

		return sequence;
	}

	/// Whether a client follows the topic now.
	pub(crate) fn has_subscribers(&self) -> bool {
		return self.shared.latest.receiver_count() > 0;
	}

	/// The sequence number of the newest update, or 0 when there is none.
	#[must_use]
	pub fn latest_sequence(&self) -> u64 {
		return self.lock().latest;
	}

	/// Starts a subscription, and returns the topic's newest sequence number
	/// at that moment, which is that of the snapshot it begins with when it
	/// begins with one.
	///
	/// With `last_sequence`, the subscription begins with the updates after
	/// it, or with a snapshot when the topic no longer keeps them. Without, it
	/// begins with a snapshot, or with the next update when the topic has no
	/// snapshots.
	///
	/// Nothing falls between the log and the live updates, because the
	/// subscription is registered under the same lock as publishing.
	pub(super) fn subscribe(&self, last_sequence: Option<u64>) -> Result<(Subscription, u64), StartFailure> {
		let state = self.lock();

		if let Some(delivered) = last_sequence {
			if delivered > state.latest {
				return Err(StartFailure::AheadOfTopic { latest: state.latest });
			}

			if state.after(delivered).is_some() {
				let latest = state.latest;
				let subscription = self.subscription(delivered, None);
				drop(state);

				return Ok((subscription, latest));
			}
		}

		let Some(source) = &self.shared.snapshots else {
			if last_sequence.is_some() {
				return Err(StartFailure::BehindRetention { oldest: state.oldest() });
			}

			let latest = state.latest;
			let subscription = self.subscription(latest, None);
			drop(state);

			return Ok((subscription, latest));
		};

		drop(state);

		let snapshot = self.shared.take_snapshot(source)?;
		let sequence = snapshot.sequence;

		let update = Update { sequence, payload: snapshot.payload };

		return Ok((self.subscription(sequence, Some(update)), sequence));
	}

	fn subscription(&self, delivered: u64, snapshot: Option<Update>) -> Subscription {
		return Subscription {
			shared: Arc::clone(&self.shared),
			delivered,
			snapshot,
			receiver: self.shared.latest.subscribe(),
		};
	}

	fn lock(&self) -> MutexGuard<'_, State> {
		return self.shared.lock();
	}

	fn build(retention: usize, latest: u64, snapshots: Option<SnapshotSource>) -> Self {
		let retention = retention.max(1);
		let state = State { updates: VecDeque::with_capacity(retention), retention, latest };
		let shared = Shared { state: Mutex::new(state), latest: watch::channel(latest).0, snapshots };

		return Self { shared: Arc::new(shared) };
	}
}

impl Shared {
	/// A snapshot whose sequence number the log still reaches, so that the
	/// updates after it follow.
	fn take_snapshot(&self, source: &SnapshotSource) -> Result<Snapshot, SnapshotFailure> {
		loop {
			let snapshot = source()?;

			// Taken outside the topic's lock, so the source can take its own
			// lock first, as it does when it publishes. More updates than the
			// topic keeps can come in between, and then the next one is newer.
			if self.lock().after(snapshot.sequence).is_some() {
				return Ok(snapshot);
			}
		}
	}

	fn lock(&self) -> MutexGuard<'_, State> {
		// A panic while the lock was held cannot leave the log half written:
		// every change under it is a single push or pop.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

/// The updates of one subscriber, in order.
#[derive(Debug)]
pub(super) struct Subscription {
	shared: Arc<Shared>,
	delivered: u64,

	/// The snapshot that the subscription starts with.
	snapshot: Option<Update>,

	receiver: watch::Receiver<u64>,
}

impl Subscription {
	/// The snapshot that the subscription starts with, when it starts with
	/// one.
	pub(super) fn snapshot(&self) -> Option<&Payload> {
		return self.snapshot.as_ref().map(|update| return &update.payload);
	}

	/// Waits for updates after the last ones returned, and returns all that
	/// are ready. When the subscriber fell behind what the topic keeps, a topic
	/// with snapshots returns one in their place.
	pub(super) async fn next(&mut self) -> Result<Vec<Update>, EndReason> {
		if let Some(snapshot) = self.snapshot.take() {
			return Ok(vec![snapshot]);
		}

		loop {
			match self.take_ready() {
				Some(Ok(updates)) => return Ok(updates),
				Some(Err(reason)) => {
					let source = self.shared.snapshots.as_ref().ok_or(reason)?;
					let snapshot = self.shared.take_snapshot(source)?;
					self.delivered = snapshot.sequence;

					return Ok(vec![Update { sequence: snapshot.sequence, payload: snapshot.payload }]);
				}
				None => {}
			}

			self.receiver.changed().await.map_err(|_| EndReason::Dropped)?;
		}
	}

	fn take_ready(&mut self) -> Option<Result<Vec<Update>, EndReason>> {
		let (latest, updates) = {
			let state = self.shared.lock();

			(state.latest, state.after(self.delivered))
		};

		if latest <= self.delivered {
			return None;
		}

		self.delivered = latest;

		return Some(updates.ok_or(EndReason::Behind));
	}
}
