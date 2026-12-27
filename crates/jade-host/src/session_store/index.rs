use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::HostSessions;
use jade_protocol::IndexSnapshot;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::SessionRemoved;
use jade_protocol::SessionState;
use jade_protocol::Update;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

/// The sessions as the sidebar lists them (D-0069), and the
/// topic `index` that tells clients when one changes (D-0083).
///
/// A subscription to the topic that gives no sequence number starts with a
/// snapshot of every session. The sequence numbers live in memory, so they
/// start again with the host (D-0081).
pub struct SessionIndex {
	sessions: Mutex<Vec<Session>>,
	topic: Topic,
}

impl SessionIndex {
	/// An index of `sessions`, in the order the list shows them.
	#[must_use]
	pub fn new(sessions: Vec<Session>) -> Arc<Self> {
		return Arc::new_cyclic(|index: &Weak<Self>| {
			let index = index.clone();

			let topic = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return index.upgrade().map(|index| return index.snapshot());
			});

			return Self { sessions: Mutex::new(sessions), topic };
		});
	}

	/// The topic `index`.
	#[must_use]
	pub const fn topic(&self) -> &Topic {
		return &self.topic;
	}

	/// The sessions, and the sequence number of the topic that they reflect.
	#[must_use]
	pub fn list(&self) -> SessionListResult {
		let sessions = self.lock();

		return SessionListResult { sessions: sessions.clone(), sequence: self.topic.latest_sequence() };
	}

	/// The work of the sessions, with `starting` requests that start one. All
	/// sessions are read at one time, so one that changes meanwhile counts.
	#[must_use]
	pub fn work(&self, starting: u64) -> HostSessions {
		return self.work_among(starting, |_| return true);
	}

	/// The same for the sessions that `chosen` takes.
	#[must_use]
	pub fn work_among(&self, starting: u64, chosen: impl Fn(&Session) -> bool) -> HostSessions {
		return self.lock().iter().filter(|session| return chosen(session)).fold(
			HostSessions { starting, ..HostSessions::default() },
			|mut work, session| {
				let works = session.state == SessionState::Working && !session.waiting_for_person;

				work.waiting_for_person += u64::from(session.waiting_for_person);
				work.working += u64::from(works);

				return work;
			},
		);
	}

	/// How many sessions that agents started have a turn. Those that wait for the
	/// person do not count (D-0160).
	#[must_use]
	pub fn working_started(&self) -> u64 {
		let count = self
			.lock()
			.iter()
			.filter(|session| {
				return session.parent.is_some()
					&& session.state == SessionState::Working
					&& !session.waiting_for_person;
			})
			.count();

		return u64::try_from(count).unwrap_or(u64::MAX);
	}

	/// Adds a session, or replaces the one with the same identifier, and tells
	/// the subscribers.
	pub fn upsert(&self, session: &Session) {
		let mut sessions = self.lock();

		match sessions.iter_mut().find(|known| return known.identifier == session.identifier) {
			Some(known) => known.clone_from(session),
			None => sessions.push(session.clone()),
		}

		self.topic.publish(&Update::IndexSession(session.clone()));
		drop(sessions);
	}

	/// Removes a session and tells the subscribers. A session that the index
	/// does not have changes nothing.
	pub fn remove(&self, session: &SessionIdentifier) {
		let mut sessions = self.lock();
		let before = sessions.len();

		sessions.retain(|known| return known.identifier != *session);

		if sessions.len() < before {
			self.topic
				.publish(&Update::IndexSessionRemoved(SessionRemoved { session: session.clone() }));
		}

		drop(sessions);
	}

	fn snapshot(&self) -> Snapshot {
		let SessionListResult { sessions, sequence } = self.list();

		return Snapshot { sequence, payload: Payload::from(&Update::IndexSnapshot(IndexSnapshot { sessions })) };
	}

	fn lock(&self) -> MutexGuard<'_, Vec<Session>> {
		// Each change under the lock is one assignment or push, followed by a
		// publication, so a panic leaves the list usable.
		return self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
	}
}
