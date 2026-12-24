use super::caller::Caller;
use super::router::Handler;
use super::router::run_handler;
use jade_protocol::ErrorObject;
use jade_protocol::error_code;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::hash::BuildHasher;
use std::hash::RandomState;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use tokio::sync::watch;

/// How many keys the host remembers.
pub(super) const DEFAULT_CAPACITY: usize = 1024;

type Outcome = Result<Value, ErrorObject>;

struct Entry {
	method: String,

	/// The hash of the parameters, which tells a retry from another request. The
	/// parameters themselves can hold megabytes of images (T-0022).
	parameters: u64,

	outcome: watch::Receiver<Option<Outcome>>,
}

#[derive(Default)]
struct Entries {
	by_key: HashMap<String, Arc<Entry>>,
	oldest_first: VecDeque<String>,
}

/// The first result of every request that carried an idempotency key (D-0041).
///
/// The host keeps one store for all connections, so that a request retried
/// after a reconnect finds the result of the first try. The store keeps the
/// most recent keys. An error counts as a result: the host does not run a
/// request again because its first run failed.
pub(super) struct IdempotencyStore {
	entries: Mutex<Entries>,
	capacity: usize,
	hasher: RandomState,
}

impl IdempotencyStore {
	pub(super) fn new(capacity: usize) -> Self {
		return Self { entries: Mutex::new(Entries::default()), capacity: capacity.max(1), hasher: RandomState::new() };
	}

	#[cfg(test)]
	pub(super) fn len(&self) -> usize {
		return self.entries.lock().unwrap_or_else(PoisonError::into_inner).by_key.len();
	}

	/// Runs `handler` unless `key` was seen before, and returns the first
	/// result either way.
	///
	/// A request that arrives while the first one still runs waits for it.
	/// The handler runs in a task of its own, so it finishes and stores its
	/// result even when the connection that asked for it goes away.
	pub(super) async fn run(
		&self,
		key: String,
		method: &str,
		parameters: Option<Value>,
		caller: Caller,
		handler: Handler,
	) -> Outcome {
		let mut receiver = self.start_or_join(key, method, parameters, caller, handler)?;

		let outcome = receiver.wait_for(Option::is_some).await.map_err(|_| lost_result())?.clone();

		return outcome.unwrap_or_else(|| Err(lost_result()));
	}

	/// Finds the request of `key`, or starts it. Returns where its result
	/// will appear.
	fn start_or_join(
		&self,
		key: String,
		method: &str,
		parameters: Option<Value>,
		caller: Caller,
		handler: Handler,
	) -> Result<watch::Receiver<Option<Outcome>>, ErrorObject> {
		let hash = self.hasher.hash_one(&parameters);
		let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);

		if let Some(entry) = entries.by_key.get(&key) {
			if entry.method != method || entry.parameters != hash {
				return Err(ErrorObject::new(
					error_code::IDEMPOTENCY_KEY_REUSED,
					"the idempotency key belongs to a different request",
				));
			}

			return Ok(entry.outcome.clone());
		}

		let (sender, receiver) = watch::channel(None);
		let entry = Entry { method: method.to_owned(), parameters: hash, outcome: receiver.clone() };

		entries.by_key.insert(key.clone(), Arc::new(entry));
		entries.oldest_first.push_back(key);
		self.evict(&mut entries);

		drop(entries);

		tokio::spawn(async move {
			let outcome = run_handler(&handler, caller, parameters).await;
			sender.send_replace(Some(outcome));
		});

		return Ok(receiver);
	}

	/// Forgets the oldest keys whose requests finished, wherever they are in
	/// the order, until the store is within its capacity. A request that has
	/// not finished stays, and it does not hold back the ones behind it.
	fn evict(&self, entries: &mut Entries) {
		let mut excess = entries.by_key.len().saturating_sub(self.capacity);

		if excess == 0 {
			return;
		}

		let Entries { by_key, oldest_first } = entries;

		oldest_first.retain(|key| {
			if excess == 0 || by_key.get(key).is_some_and(|entry| entry.outcome.borrow().is_none()) {
				return true;
			}

			by_key.remove(key);
			excess -= 1;

			return false;
		});
	}
}

fn lost_result() -> ErrorObject {
	return ErrorObject::new(error_code::INTERNAL_ERROR, "the host stopped before the request finished");
}
