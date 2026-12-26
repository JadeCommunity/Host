//! The topic `started/<identifier>`: what the sessions under one do (T-0200).
//!
//! Nothing keeps it up to date while no client follows it. Each change of a session
//! only leaves a sign at those above it, and a task of the topic then looks at the
//! sessions again and publishes what differs from what it showed last. So a change
//! that comes in the middle of another, with locks held, costs nothing there, and
//! many changes at once are one look.
//!
//! What a person answers is shown at once. The activity and the cost change with
//! almost every line of an agent, so they are shown at most once a second.

use super::SessionRecord;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::Cost;
use jade_protocol::EndedTurn;
use jade_protocol::QueuePause;
use jade_protocol::SessionRemoved;
use jade_protocol::SessionState;
use jade_protocol::StartedEntry;
use jade_protocol::StartedSnapshot;
use jade_protocol::StartedTotal;
use jade_protocol::Update;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::select;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio::time::sleep_until;

/// How many updates the topic keeps for a client that comes back.
const RETENTION: usize = 256;

/// How often the activity and the cost are shown at most.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);

/// How long the topic is looked after without a client, for the one that is about
/// to subscribe.
const ARRIVAL: Duration = Duration::from_secs(10);

/// What a change of a session means for the topics above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sign {
	/// Its activity or its cost.
	Progress,

	/// Anything else that an entry has.
	State,
}

impl Sign {
	/// What `update` of a session means, or nothing when no entry shows it.
	pub(super) fn of(update: &Update) -> Option<Self> {
		return match update {
			Update::SessionToolCall(_) | Update::SessionUsage(_) => Some(Self::Progress),
			Update::SessionTurn(_)
			| Update::SessionPermissionRequest(_)
			| Update::SessionQuestion(_)
			| Update::SessionQueue(_)
			| Update::SessionQueuedPrompt(_) => Some(Self::State),
			Update::SessionDetails(details) => {
				(details.state.is_some() || details.waiting_for_person.is_some() || details.woken_too_often.is_some())
					.then_some(Self::State)
			}
			_ => None,
		};
	}
}

/// The topic of the sessions under one, once a client asked for it.
#[derive(Default)]
pub(super) struct Overview {
	followed: OnceLock<Arc<Followed>>,
}

struct Followed {
	topic: Topic,

	/// What the topic showed last. Taken before the states of the sessions.
	shown: Mutex<Shown>,

	/// Whether more than the activity and the cost changed since the last look.
	state_changed: AtomicBool,
	changed: Notify,

	/// Until when a client can be about to subscribe.
	arrival: Mutex<Instant>,
}

#[derive(Default)]
struct Shown {
	sessions: Vec<StartedEntry>,
	total: Vec<Cost>,
}

impl Overview {
	/// Leaves a sign that something under the session changed.
	pub(super) fn tell(&self, sign: Sign) {
		let Some(followed) = self.followed.get() else {
			return;
		};

		if sign == Sign::State {
			followed.state_changed.store(true, Ordering::Release);
		}

		followed.changed.notify_one();
	}
}

impl Drop for Overview {
	fn drop(&mut self) {
		// The task of the topic finds that the session is gone, and ends.
		self.tell(Sign::State);
	}
}

impl SessionRecord {
	/// The topic of the sessions under this one, for a client that subscribes now. The
	/// first call starts the task that looks after it.
	pub(in crate::agent) fn started_topic(self: &Arc<Self>) -> Topic {
		let followed = self.overview.followed.get_or_init(|| {
			let record = Arc::downgrade(self);

			let topic = Topic::with_snapshots(RETENTION, 0, {
				let record = Weak::clone(&record);

				move || return record.upgrade().and_then(|record| return record.started_snapshot())
			});

			let followed = Arc::new(Followed {
				topic,
				shown: Mutex::default(),
				state_changed: AtomicBool::default(),
				changed: Notify::new(),
				arrival: Mutex::new(Instant::now()),
			});

			tokio::spawn(look_after(record, Arc::clone(&followed)));

			return followed;
		});

		*lock(&followed.arrival) = Instant::now() + ARRIVAL;

		// Nobody looked while no client followed it, and one that comes back goes on from the last update that it got.
		followed.show(&mut lock(&followed.shown), self, true);

		return followed.topic.clone();
	}

	/// Tells every session above this one that it changed.
	pub(super) fn tell_overviews(&self, sign: Sign) {
		let mut above = self.parent();

		while let Some(session) = above {
			session.overview.tell(sign);
			above = session.parent();
		}
	}

	fn started_snapshot(&self) -> Option<Snapshot> {
		let followed = self.overview.followed.get()?;
		let mut shown = lock(&followed.shown);

		followed.show(&mut shown, self, true);

		let snapshot = StartedSnapshot { sessions: shown.sessions.clone(), total: shown.total.clone() };

		// Under the lock, so that it is the number of the last update that the snapshot has.
		let sequence = followed.topic.latest_sequence();
		drop(shown);

		return Some(Snapshot { sequence, payload: (&Update::StartedSnapshot(snapshot)).into() });
	}

	/// What the topic of the parent shows of this session.
	fn overview_entry(&self) -> StartedEntry {
		let waits_for_sessions = u64::try_from(self.count_awaited()).unwrap_or(u64::MAX);

		let waiting_below = self
			.below()
			.iter()
			.filter(|session| return session.needs_person())
			.map(|session| return session.identifier.clone())
			.collect();

		let state = self.lock();
		let details = state.cache.details();
		let facts = state.cache.facts();
		let turn = facts.last_turn.as_ref();
		let running = turn.filter(|turn| return turn.ended_at.is_none() && turn.stop_reason.is_none());

		let last_turn = turn.filter(|_| return running.is_none()).map(|turn| {
			return EndedTurn {
				started_at: turn.started_at,
				ended_at: turn.ended_at,
				stop_reason: turn.stop_reason.clone(),
				cost: None,
			};
		});

		let content = state.cache.loaded_content();

		// When nothing read the queue since the host started, that is what paused it.
		let paused = content.map_or_else(
			|| return details.queue_paused.then_some(QueuePause::HostStopped),
			|content| return content.queue().paused.clone(),
		);

		let (permission_requests, questions) =
			content.map_or_default(|content| return content.requests().pending_for_client());

		let entry = StartedEntry {
			session: self.identifier.clone(),
			activity: running.and_then(|turn| return content?.running_tool(&turn.prompt)),
			since: running
				.map(|turn| return turn.started_at)
				.or_else(|| return turn.and_then(|turn| return turn.ended_at)),
			last_turn,
			cost: facts.cost.clone(),
			permission_requests,
			questions,
			waits_for_sessions,
			paused,
			waiting_below,
		};

		drop(state);

		return entry;
	}

	/// Whether nothing goes on here until the person answers or lets it.
	fn needs_person(&self) -> bool {
		let details = self.details();

		return details.waiting_for_person || details.woken_too_often;
	}

	/// What all sessions under this one cost, one amount for each currency.
	fn cost_below(&self) -> Vec<Cost> {
		let mut amounts: BTreeMap<String, f64> = BTreeMap::new();

		for session in self.below() {
			let cost = session.lock().cache.facts().cost.clone();

			if let Some(Cost { amount, currency }) = cost {
				*amounts.entry(currency).or_default() += amount;
			}
		}

		return amounts
			.into_iter()
			.map(|(currency, amount)| return Cost { amount, currency })
			.collect();
	}
}

impl Followed {
	/// Publishes what changed since the last look. Without `shows_progress`, a change
	/// of the activity or the cost alone waits. Returns whether one does.
	fn show(&self, shown: &mut Shown, record: &SessionRecord, shows_progress: bool) -> bool {
		let mut before = std::mem::take(&mut shown.sessions);
		let mut waits = false;

		for session in record.started() {
			let is_settled = session.lock().cache.details().state == SessionState::Settled;

			if is_settled {
				continue;
			}

			let entry = session.overview_entry();
			let position = before.iter().position(|old| return old.session == entry.session);
			let old = position.map(|position| return before.remove(position));

			match old {
				Some(old) if old == entry => shown.sessions.push(old),
				Some(old) if !shows_progress && is_progress(&old, &entry) => {
					waits = true;
					shown.sessions.push(old);
				}
				_ => {
					self.topic.publish(&Update::StartedSession(entry.clone()));
					shown.sessions.push(entry);
				}
			}
		}

		for gone in before {
			self.topic
				.publish(&Update::StartedSessionRemoved(SessionRemoved { session: gone.session }));
		}

		let total = record.cost_below();

		if total != shown.total {
			if shows_progress {
				self.topic.publish(&Update::StartedTotal(StartedTotal { total: total.clone() }));
				shown.total = total;
			} else {
				waits = true;
			}
		}

		return waits;
	}

	fn has_client(&self) -> bool {
		return self.topic.has_subscribers() || Instant::now() < *lock(&self.arrival);
	}
}

/// Looks at the sessions under `record` after each sign, until that is gone.
async fn look_after(record: Weak<SessionRecord>, followed: Arc<Followed>) {
	let mut next_progress = Instant::now();
	let mut waits = false;

	loop {
		select! {
			() = followed.changed.notified() => {}
			() = sleep_until(next_progress), if waits => {}
		}

		let Some(record) = record.upgrade() else {
			return;
		};

		if !followed.has_client() {
			waits = false;

			continue;
		}

		let shows_progress = Instant::now() >= next_progress;

		if !followed.state_changed.swap(false, Ordering::Acquire) && !shows_progress {
			waits = true;

			continue;
		}

		waits = followed.show(&mut lock(&followed.shown), &record, shows_progress);

		if shows_progress {
			next_progress = Instant::now() + PROGRESS_INTERVAL;
		}
	}
}

/// Whether the two entries of a session differ in its activity or its cost alone.
fn is_progress(old: &StartedEntry, new: &StartedEntry) -> bool {
	let same = StartedEntry { activity: old.activity.clone(), cost: old.cost.clone(), ..new.clone() };

	return same == *old;
}

/// Each change under these locks replaces a value whole, so a panic leaves it usable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	return mutex.lock().unwrap_or_else(PoisonError::into_inner);
}
