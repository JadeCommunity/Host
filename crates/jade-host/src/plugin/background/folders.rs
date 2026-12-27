//! The folders in which a plugin may start a program: those in which the person
//! works with agents, and the worktrees of their repositories.

use super::ProgramFolders;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use tokio::task::spawn_blocking;

/// The folder behind `folder`, without links and `..`, when a program may run
/// there. Nothing otherwise, also when there is no such folder.
///
/// The program has to start in the folder that this returns. A link that changes
/// after the look then leads nowhere else.
pub(super) async fn allowed_folder(folders: ProgramFolders, folder: PathBuf) -> Option<PathBuf> {
	return spawn_blocking(move || return find_allowed(&folders.list(), &folder))
		.await
		.ok()
		.flatten();
}

/// [`allowed_folder`] for the folders `known`, in which the person works. The search of
/// files and the mentions of a prompt ask the same (T-0168).
pub fn find_allowed(known: &[PathBuf], folder: &Path) -> Option<PathBuf> {
	if !folder.is_absolute() {
		return None;
	}

	let folder = fs::canonicalize(folder).ok().filter(|folder| return folder.is_dir())?;

	// A folder that is gone allows nothing.
	let known: Vec<PathBuf> = known.iter().filter_map(|folder| return fs::canonicalize(folder).ok()).collect();

	let is_allowed = known.iter().any(|known| return folder.starts_with(known)) || is_in_worktree(&folder, &known);

	return is_allowed.then_some(folder);
}

/// Whether `folder` is in a worktree of a repository that is inside of one of the
/// `known` folders, or that one of them is a part of.
fn is_in_worktree(folder: &Path, known: &[PathBuf]) -> bool {
	let around: Vec<PathBuf> = known.iter().filter_map(|known| return repository_around(known)).collect();

	return folder.ancestors().filter_map(repository_of).any(|repository| {
		return around.contains(&repository) || known.iter().any(|known| return repository.starts_with(known));
	});
}

/// The repository that `folder` is a part of.
fn repository_around(folder: &Path) -> Option<PathBuf> {
	return folder
		.ancestors()
		.find(|folder| return folder.join(".git").exists())
		.and_then(repository_of);
}

/// The folder in which git keeps the repository whose files are in `folder`, when
/// that is the main worktree or a linked one.
///
/// The `.git` of a linked worktree is a file that names a folder of the repository.
/// Anybody can write such a file, so this also asks the repository: it must have the
/// worktree in its own list, with the way back to that file. A link with the name
/// `.git` says nothing for the same reason.
fn repository_of(folder: &Path) -> Option<PathBuf> {
	let entry = folder.join(".git");
	let kind = fs::symlink_metadata(&entry).ok()?.file_type();

	if kind.is_dir() {
		return fs::canonicalize(entry).ok();
	}

	if !kind.is_file() {
		return None;
	}

	let content = fs::read(&entry).ok()?;
	let administration = resolve(folder, content.strip_prefix(b"gitdir:")?)?;
	let way_back = resolve(&administration, &fs::read(administration.join("gitdir")).ok()?)?;
	let worktrees = administration.parent()?;

	if worktrees.file_name() != Some(OsStr::new("worktrees")) || way_back != fs::canonicalize(entry).ok()? {
		return None;
	}

	return worktrees.parent().map(Path::to_path_buf);
}

/// The path that git wrote as `text`, which can be relative to `folder`.
fn resolve(folder: &Path, text: &[u8]) -> Option<PathBuf> {
	return fs::canonicalize(folder.join(OsStr::from_bytes(text.trim_ascii()))).ok();
}
