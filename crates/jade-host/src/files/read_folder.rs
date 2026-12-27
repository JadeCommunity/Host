use super::index::FileIndex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::watch;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

/// How long an index counts as new. One that took long counts for longer, so that the
/// host does not walk a large folder all the time while a person types.
const NEW_FOR: Duration = Duration::from_secs(2);
const NEW_FOR_WALKS: u32 = 10;

/// How long a search waits for a walk: for the first one, and for one that only brings what
/// changed since the last.
const FIRST_PATIENCE: Duration = Duration::from_millis(400);
const NEXT_PATIENCE: Duration = Duration::from_millis(60);

/// What the host keeps of a folder while a person looks for files in it.
pub(super) struct ReadFolder {
	folder: PathBuf,
	index: watch::Sender<Option<Arc<FileIndex>>>,
	is_reading: AtomicBool,
	used_at: Mutex<Instant>,
}

impl ReadFolder {
	pub fn new(folder: PathBuf) -> Self {
		return Self {
			folder,
			index: watch::Sender::new(None),
			is_reading: AtomicBool::new(false),
			used_at: Mutex::new(Instant::now()),
		};
	}

	/// The files of the folder, and whether the host still reads it. Nothing before the first
	/// walk ended.
	pub async fn index(self: &Arc<Self>) -> (Option<Arc<FileIndex>>, bool) {
		*self.used_at.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();

		let mut told = self.index.subscribe();
		let known = told.borrow_and_update().clone();

		if known.as_ref().is_some_and(|index| return is_new(index)) {
			return (known, false);
		}

		self.read_again();

		let patience = known.map_or(FIRST_PATIENCE, |_| return NEXT_PATIENCE);
		let is_read = matches!(timeout(patience, told.changed()).await, Ok(Ok(())));
		let index = told.borrow().clone();

		return (index, !is_read);
	}

	/// How long ago the last search was.
	pub fn unused_for(&self) -> Duration {
		return self.used_at.lock().unwrap_or_else(PoisonError::into_inner).elapsed();
	}

	/// Walks the folder beside the search, unless that happens already.
	fn read_again(self: &Arc<Self>) {
		if self.is_reading.swap(true, Ordering::AcqRel) {
			return;
		}

		let read = Arc::clone(self);

		tokio::spawn(async move {
			let folder = read.folder.clone();

			if let Ok(index) = spawn_blocking(move || return FileIndex::read(&folder)).await {
				// Before the news, so that whoever hears them can have the folder read again.
				read.is_reading.store(false, Ordering::Release);
				read.index.send_replace(Some(Arc::new(index)));
			}

			read.is_reading.store(false, Ordering::Release);
		});
	}
}

fn is_new(index: &FileIndex) -> bool {
	return index.read_at.elapsed() < NEW_FOR.max(index.took * NEW_FOR_WALKS);
}
