//! The files that a person mentions in a prompt (T-0168): the search that a client
//! completes a mention with, and the check of the mentions that a prompt has.
//!
//! The host walks a folder when somebody looks for a file in it, and keeps what it found
//! for as long as they go on. Nothing watches the folder: a search in what is older than a
//! moment has it walked again, and answers with what it knows when that takes too long.
//!
//! A search never leaves the folder of the project or of the session and the worktrees of
//! the repositories there.

pub(crate) use self::mentions::check_mentions;
pub use self::methods::add_file_methods;

use self::index::FileIndex;
use self::ranking::SearchedIndex;
use self::read_folder::ReadFolder;
use self::worked_in::WorkedIn;
use crate::agent::Sessions;
use crate::session_store::RequestFailure;
use crate::session_store::SessionStore;
use jade_protocol::FileSearchResult;
use jade_protocol::FoundFile;
use jade_protocol::ProjectSearchFilesError;
use jade_protocol::ProjectSearchFilesParameters;
use jade_protocol::SessionSearchFilesError;
use jade_protocol::SessionSearchFilesParameters;
use jade_protocol::mention_text;
use jade_protocol::method::reason::ProjectNotFound;
use jade_protocol::method::reason::SessionNotFound;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::Weak;
use std::time::Duration;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

mod index;
mod mentions;
mod methods;
mod ranking;
mod read_folder;
mod worked_in;

#[cfg(test)]
mod tests;

/// The most files that a search gives.
const MAXIMUM_FILES: usize = 50;

/// The most files that a session edited which come first.
const EDITED_FILES: u32 = 500;

/// How long the host keeps the files of a folder after the last search in it.
const KEPT_FOR: Duration = Duration::from_secs(120);

/// The search of files. Clones share what it read.
#[derive(Clone)]
pub struct FileSearch {
	sessions: Sessions,
	store: Arc<SessionStore>,
	folders: Arc<ReadFolders>,
}

type ReadFolders = Mutex<HashMap<PathBuf, Arc<ReadFolder>>>;

impl FileSearch {
	#[must_use]
	pub fn new(sessions: Sessions, store: Arc<SessionStore>) -> Self {
		return Self { sessions, store, folders: Arc::default() };
	}

	/// The files where a session works.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, and when the database cannot be read.
	pub async fn search_session(
		&self,
		parameters: &SessionSearchFilesParameters,
	) -> Result<FileSearchResult, RequestFailure<SessionSearchFilesError>> {
		let SessionSearchFilesParameters { session, query } = parameters;

		let folder = self
			.sessions
			.folder(session)
			.ok_or_else(|| return RequestFailure::rejected(SessionNotFound { session: session.clone() }))?;

		let edited = self.store.edited_paths(session, EDITED_FILES)?;

		return Ok(self.search(folder, self.sessions.worktrees(session), edited, query).await);
	}

	/// The files of a project.
	///
	/// # Errors
	///
	/// Fails when no project has the identifier, and when the database cannot be read.
	pub async fn search_project(
		&self,
		parameters: &ProjectSearchFilesParameters,
	) -> Result<FileSearchResult, RequestFailure<ProjectSearchFilesError>> {
		let ProjectSearchFilesParameters { project, query } = parameters;

		let stored = self
			.store
			.project(project)?
			.ok_or_else(|| return RequestFailure::rejected(ProjectNotFound { project: project.clone() }))?;

		return Ok(self.search(stored.folder, Vec::new(), Vec::new(), query).await);
	}

	async fn search(
		&self,
		folder: PathBuf,
		worktrees: Vec<PathBuf>,
		edited: Vec<String>,
		query: &str,
	) -> FileSearchResult {
		let look = spawn_blocking(move || {
			let folder = fs::canonicalize(folder).ok()?;
			let worked_in = WorkedIn::read(&folder, &worktrees, &edited);

			return Some((folder, worked_in));
		});

		// A folder that is gone has no files.
		let Ok(Some((folder, worked_in))) = look.await else {
			return empty(false);
		};

		let (of_folder, mut is_reading) = self.read(&folder).index().await;

		let mut indexes: Vec<(PathBuf, Arc<FileIndex>)> = Vec::with_capacity(1 + worked_in.worktrees.len());

		for worktree in &worked_in.worktrees {
			// The walk of the folder does not come to one outside of it, or to one that a repository ignores.
			if of_folder.as_ref().is_none_or(|index| return has(index, &folder, worktree)) {
				continue;
			}

			let (index, is_reading_worktree) = self.read(worktree).index().await;

			is_reading |= is_reading_worktree;
			indexes.extend(index.map(|index| return (worktree.clone(), index)));
		}

		indexes.extend(of_folder.map(|index| return (folder.clone(), index)));

		let query = query.to_owned();

		return spawn_blocking(move || return find(&folder, &indexes, &worked_in, &query, is_reading))
			.await
			.unwrap_or_else(|_| return empty(is_reading));
	}

	/// What the host keeps of `folder`.
	fn read(&self, folder: &Path) -> Arc<ReadFolder> {
		let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);

		if let Some(read) = folders.get(folder) {
			return Arc::clone(read);
		}

		let read = Arc::new(ReadFolder::new(folder.to_path_buf()));

		folders.insert(folder.to_path_buf(), Arc::clone(&read));
		drop(folders);
		tokio::spawn(forget_unused(Arc::downgrade(&self.folders), folder.to_path_buf()));

		return read;
	}
}

/// Forgets the files of `folder` once nobody looks for one there any more.
async fn forget_unused(folders: Weak<ReadFolders>, folder: PathBuf) {
	loop {
		sleep(KEPT_FOR).await;

		let Some(folders) = folders.upgrade() else {
			return;
		};

		let mut folders = folders.lock().unwrap_or_else(PoisonError::into_inner);

		let is_used = folders.get(&folder).is_some_and(|read| return read.unused_for() < KEPT_FOR);

		if !is_used {
			folders.remove(&folder);
			drop(folders);

			return;
		}

		drop(folders);
	}
}

const fn empty(reading: bool) -> FileSearchResult {
	return FileSearchResult { files: Vec::new(), total: 0, reading };
}

/// Whether the walk of `folder` came to `worktree`.
fn has(index: &FileIndex, folder: &Path, worktree: &Path) -> bool {
	return worktree.strip_prefix(folder).ok().and_then(Path::to_str).is_some_and(|path| {
		return index.entries.binary_search_by(|entry| return (*entry.path).cmp(path)).is_ok();
	});
}

/// Looks for `query` in `indexes`, each with its folder, for a session that runs in `folder`.
fn find(
	folder: &Path,
	indexes: &[(PathBuf, Arc<FileIndex>)],
	worked_in: &WorkedIn,
	query: &str,
	reading: bool,
) -> FileSearchResult {
	let worktrees: Vec<Vec<String>> = indexes
		.iter()
		.map(|(root, _)| {
			return worked_in
				.worktrees
				.iter()
				.filter_map(|worktree| return worktree.strip_prefix(root).ok()?.to_str())
				.map(|path| {
					return match path {
						"" => String::new(),
						path => format!("{path}/"),
					};
				})
				.collect();
		})
		.collect();

	let searched: Vec<SearchedIndex> = indexes
		.iter()
		.zip(&worktrees)
		.map(|((root, index), worktrees)| {
			return SearchedIndex {
				index,
				edited: worked_in
					.edited
					.iter()
					.enumerate()
					.filter_map(|(order, path)| return Some((path.strip_prefix(root).ok()?.to_str()?, order)))
					.collect(),
				worked_in: worktrees.iter().map(String::as_str).collect(),
			};
		})
		.collect();

	let (hits, total) = ranking::search(&searched, query, MAXIMUM_FILES);

	let files = hits
		.into_iter()
		.filter_map(|hit| {
			let (root, index) = &indexes[hit.index];
			let entry = &index.entries[hit.entry];
			let path = path_from(folder, root, &entry.path)?;

			return Some(FoundFile {
				mention: mention_text(&path, &entry.kind)?,
				path,
				kind: entry.kind.clone(),
				changed: searched[hit.index].edited.contains_key(&*entry.path),
			});
		})
		.collect();

	return FileSearchResult { files, total, reading };
}

/// The path of an entry of the index of `root`, from `folder` when it is in there.
fn path_from(folder: &Path, root: &Path, path: &str) -> Option<String> {
	let path = root.join(path);

	return path.strip_prefix(folder).unwrap_or(&path).to_str().map(str::to_owned);
}
