use ignore::DirEntry;
use ignore::WalkBuilder;
use ignore::WalkState;
use jade_protocol::FileKind;
use jade_protocol::mention_text;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::thread::available_parallelism;
use std::time::Duration;
use std::time::Instant;

/// The most files and folders that the host keeps of one folder. A home directory has
/// more, and a search in one finds what the walk came to first.
const MAXIMUM_ENTRIES: usize = 500_000;

/// How long a walk may take.
const LONGEST_WALK: Duration = Duration::from_secs(20);

/// The most threads of a walk, because the person works on the same machine.
const MAXIMUM_THREADS: usize = 4;

/// The files and the folders under a folder that git does not ignore, in the order of
/// their paths.
pub(super) struct FileIndex {
	pub entries: Vec<Entry>,

	/// When the walk ended, and how long it took.
	pub read_at: Instant,
	pub took: Duration,
}

pub(super) struct Entry {
	/// The path from the folder of the index.
	pub path: Box<str>,

	/// Where the name starts in the path.
	pub name: usize,

	pub kind: FileKind,

	/// Whether it is in a linked worktree under the folder of the index, whose files are
	/// those of another folder once more.
	pub is_in_worktree: bool,
}

impl Entry {
	fn new(path: &str, kind: FileKind) -> Self {
		let name = path.rfind('/').map_or(0, |slash| return slash + 1);

		return Self { path: path.into(), name, kind, is_in_worktree: false };
	}

	pub fn name(&self) -> &str {
		return &self.path[self.name..];
	}
}

/// What a walk comes to.
enum Found {
	Entry(Entry),

	/// The folder at this path is a linked worktree.
	Worktree(String),
}

impl FileIndex {
	/// Walks `folder`. It leaves out what git ignores, in each repository that it comes to,
	/// the folders of git itself, links that lead out of `folder`, and paths that no text can
	/// name. It goes into no link.
	pub fn read(folder: &Path) -> Self {
		let started_at = Instant::now();
		let threads = available_parallelism().map_or(1, |threads| return threads.get().min(MAXIMUM_THREADS));
		let (sender, found) = mpsc::channel();

		let walk = WalkBuilder::new(folder)
			// A name with a dot is no secret, as in `.github`.
			.hidden(false)
			// Only what git reads counts.
			.ignore(false)
			.threads(threads)
			.filter_entry(|entry| {
				return entry.file_name() != ".git" || !entry.file_type().is_some_and(|kind| return kind.is_dir());
			})
			.build_parallel();

		walk.run(|| {
			let sender = sender.clone();

			return Box::new(move |entry| {
				if started_at.elapsed() > LONGEST_WALK {
					return WalkState::Quit;
				}

				let read = entry.ok().and_then(|entry| return read_entry(folder, &entry));

				return match read.map(|read| return sender.send(read)) {
					Some(Err(_)) => WalkState::Quit,
					_ => WalkState::Continue,
				};
			});
		});

		drop(sender);

		let mut entries = Vec::new();
		let mut worktrees = Vec::new();

		for found in found {
			match found {
				Found::Entry(entry) if entries.len() < MAXIMUM_ENTRIES => entries.push(entry),
				Found::Entry(_) => {}
				Found::Worktree(worktree) => worktrees.push(worktree),
			}
		}

		entries.sort_unstable_by(|left, right| return left.path.cmp(&right.path));

		for worktree in worktrees {
			mark_worktree(&mut entries, &worktree);
		}

		return Self { entries, read_at: Instant::now(), took: started_at.elapsed() };
	}
}

fn read_entry(folder: &Path, entry: &DirEntry) -> Option<Found> {
	let path = entry.path().strip_prefix(folder).ok()?.to_str()?;

	if entry.file_name() == OsStr::new(".git") {
		return read_worktree(path, entry.path());
	}

	let kind = kind_of(folder, entry)?;

	// The folder itself has an empty path, and so no mention.
	return mention_text(path, &kind).map(|_| return Found::Entry(Entry::new(path, kind)));
}

/// What an entry is, or nothing for a link that leads out of `folder` or nowhere.
fn kind_of(folder: &Path, entry: &DirEntry) -> Option<FileKind> {
	if !entry.path_is_symlink() {
		return Some(kind(entry.file_type()?.is_dir()));
	}

	let target = fs::canonicalize(entry.path()).ok()?;

	return target.starts_with(folder).then(|| return kind(target.is_dir()));
}

const fn kind(is_folder: bool) -> FileKind {
	if is_folder {
		return FileKind::Folder;
	}

	return FileKind::File;
}

/// The folder around the file `.git` at `path`, when that is a linked worktree and not a
/// submodule.
fn read_worktree(path: &str, file: &Path) -> Option<Found> {
	let around = path.strip_suffix(".git").filter(|around| return !around.is_empty())?;
	let repository = fs::read_to_string(file).ok()?;

	return repository
		.contains("/worktrees/")
		.then(|| return Found::Worktree(around.to_owned()));
}

/// Marks the entries under `worktree`, a path that ends with a slash. They stand together,
/// because the entries are in the order of their paths.
fn mark_worktree(entries: &mut [Entry], worktree: &str) {
	let start = entries.partition_point(|entry| return *entry.path < *worktree);

	for entry in &mut entries[start..] {
		if !entry.path.starts_with(worktree) {
			break;
		}

		entry.is_in_worktree = true;
	}
}
