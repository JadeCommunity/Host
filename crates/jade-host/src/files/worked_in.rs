use crate::plugin::find_allowed;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// Where a session works: in the worktrees that it got, and where its agent said that it edited
/// files.
pub(super) struct WorkedIn {
	/// The files, the last edited one first, in folders without links.
	pub edited: Vec<PathBuf>,

	/// The worktrees of the session, and the repositories and the worktrees with those files,
	/// apart from one that has the folder of the session in it. Each one is in that folder, or is a worktree of a repository there.
	pub worktrees: Vec<PathBuf>,
}

/// A folder in which the agent edited files.
struct EditedFolder {
	path: PathBuf,

	/// The repository or the worktree around it.
	worktree: Option<PathBuf>,
}

impl WorkedIn {
	/// `own` are the worktrees that the session got, and `edited` has the paths as the agent
	/// wrote them, which can be relative to `folder`. What is not there is left out.
	pub fn read(folder: &Path, own: &[PathBuf], edited: &[String]) -> Self {
		let mut folders: HashMap<PathBuf, Option<EditedFolder>> = HashMap::new();
		let mut files = Vec::with_capacity(edited.len());

		let mut worktrees: Vec<PathBuf> = own
			.iter()
			.filter_map(|worktree| return find_allowed(&[folder.to_path_buf()], worktree))
			.filter(|worktree| return !folder.starts_with(worktree))
			.collect();

		for path in edited.iter().map(|path| return folder.join(path)) {
			let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
				continue;
			};

			let around = folders
				.entry(parent.to_path_buf())
				.or_insert_with(|| return EditedFolder::read(parent));

			let Some(around) = around else {
				continue;
			};

			files.push(around.path.join(name));

			let Some(worktree) = &around.worktree else {
				continue;
			};

			if !folder.starts_with(worktree) && !worktrees.contains(worktree) {
				worktrees.extend(find_allowed(&[folder.to_path_buf()], worktree));
			}
		}

		return Self { edited: files, worktrees };
	}
}

impl EditedFolder {
	fn read(folder: &Path) -> Option<Self> {
		let path = fs::canonicalize(folder).ok()?;
		let worktree = path
			.ancestors()
			.find(|folder| return folder.join(".git").exists())
			.map(Path::to_path_buf);

		return Some(Self { path, worktree });
	}
}
