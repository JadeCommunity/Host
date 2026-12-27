//! In which folders a plugin may start a program, with real worktrees of git.

use crate::plugin::background::find_allowed;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

/// Folders of a test: `project` is the one in which the person works.
struct Folders {
	root: PathBuf,
	_directory: TempDir,
}

impl Folders {
	fn new() -> Self {
		let directory = tempfile::tempdir().expect("a temporary folder");
		let root = directory.path().canonicalize().expect("the folder");
		let folders = Self { root, _directory: directory };

		folders.add("project");
		folders.add("outside");

		return folders;
	}

	fn path(&self, name: &str) -> PathBuf {
		return self.root.join(name);
	}

	fn add(&self, name: &str) -> PathBuf {
		let path = self.path(name);

		fs::create_dir_all(&path).expect("a folder");

		return path;
	}

	/// Makes a repository with one commit.
	fn repository(&self, name: &str) -> PathBuf {
		let path = self.add(name);
		let author = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];

		git(&path, &["init", "--quiet"]);
		git(&path, &[&author[..], &["commit", "--quiet", "--allow-empty", "--message", "First"]].concat());

		return path;
	}

	/// Makes a worktree of `repository`.
	fn worktree(&self, repository: &Path, name: &str) -> PathBuf {
		let path = self.path(name);

		git(repository, &["worktree", "add", "--quiet", "--detach", &path.to_string_lossy()]);

		return path;
	}

	/// Whether a person who works in `known` lets a plugin use `folder`.
	fn allows(&self, known: &str, folder: &Path) -> bool {
		return find_allowed(&[self.path(known)], folder).is_some();
	}
}

fn git(folder: &Path, arguments: &[&str]) {
	let mut command = Command::new("git");

	// A hook of Git runs the tests with variables that name its own repository.
	for (name, _) in std::env::vars().filter(|(name, _)| return name.starts_with("GIT_")) {
		command.env_remove(name);
	}

	let status = command.arg("-C").arg(folder).args(arguments).status().expect("git runs");

	assert!(status.success(), "git {arguments:?}");
}

#[test]
fn folder_of_the_person_and_what_is_inside_is_allowed() {
	let folders = Folders::new();
	let inside = folders.add("project/a/b");

	assert!(folders.allows("project", &folders.path("project")));
	assert_eq!(find_allowed(&[folders.path("project")], &folders.path("project/a/../a/b")), Some(inside));
}

#[test]
fn other_folders_are_refused() {
	let folders = Folders::new();
	let beside = folders.add("project-beside");
	let file = folders.path("project/file");
	fs::write(&file, "").expect("a file");

	for folder in [beside, folders.path("outside"), folders.root.clone(), file, folders.path("project/missing")] {
		assert!(!folders.allows("project", &folder), "{}", folder.display());
	}

	assert!(!folders.allows("missing", &folders.path("outside")));
	assert!(!folders.allows("project", Path::new(".")), "a path that is not absolute");
	assert_eq!(find_allowed(&[], &folders.path("project")), None);
}

#[test]
fn links_and_dots_count_as_where_they_lead() {
	let folders = Folders::new();
	let (out, into) = (folders.path("project/out"), folders.path("into"));
	symlink(folders.path("outside"), &out).expect("a link");
	symlink(folders.path("project"), &into).expect("a link");

	assert!(!folders.allows("project", &out));
	assert!(!folders.allows("project", &folders.path("project/../outside")));
	assert!(!folders.allows("project", &out.join("../project-beside")));
	assert_eq!(find_allowed(&[folders.path("project")], &into), Some(folders.path("project")));
	assert!(folders.allows("into", &folders.path("project")), "the folder of the person can be a link too");
}

#[test]
fn worktree_of_a_repository_inside_of_the_folder_is_allowed() {
	let folders = Folders::new();
	let repository = folders.repository("project/repository");
	let worktree = folders.worktree(&repository, "elsewhere/worktree");
	fs::create_dir(worktree.join("source")).expect("a folder");

	assert!(folders.allows("project", &worktree));
	assert!(folders.allows("project", &worktree.join("source")));
	assert!(!folders.allows("project", &folders.path("elsewhere")));
}

#[test]
fn worktrees_of_the_repository_around_the_folder_are_allowed() {
	let folders = Folders::new();
	let repository = folders.repository("repository");
	let first = folders.worktree(&repository, "first");
	let second = folders.worktree(&repository, "second");
	folders.add("repository/part");

	for folder in [&repository, &first, &second] {
		assert!(folders.allows("repository/part", folder), "{}", folder.display());
		assert!(folders.allows("first", folder), "{}", folder.display());
	}
}

#[test]
fn worktree_of_another_repository_is_refused() {
	let folders = Folders::new();
	folders.repository("project/repository");
	let other = folders.repository("other");
	let worktree = folders.worktree(&other, "worktree");

	assert!(!folders.allows("project", &other));
	assert!(!folders.allows("project", &worktree));
}

#[test]
fn folder_that_only_says_that_it_is_a_worktree_is_refused() {
	let folders = Folders::new();
	let repository = folders.repository("project/repository");
	folders.worktree(&repository, "worktree");
	let administration = repository.join(".git/worktrees/worktree");

	let copied = folders.add("copied");
	fs::copy(folders.path("worktree/.git"), copied.join(".git")).expect("the file");

	let whole = folders.add("whole");
	fs::write(whole.join(".git"), format!("gitdir: {}\n", repository.join(".git").display())).expect("the file");

	let linked = folders.add("linked");
	symlink(repository.join(".git"), linked.join(".git")).expect("a link");

	// A folder of its own that has the way back, but is not in the list of the repository.
	let made_up = folders.add("made-up");
	let list = folders.add("list");
	fs::write(made_up.join(".git"), format!("gitdir: {}\n", list.display())).expect("the file");
	fs::write(list.join("gitdir"), format!("{}\n", made_up.join(".git").display())).expect("the file");
	fs::write(list.join("commondir"), format!("{}\n", repository.join(".git").display())).expect("the file");

	assert!(administration.is_dir());

	for folder in [copied, whole, linked, made_up] {
		assert!(!folders.allows("project", &folder), "{}", folder.display());
	}
}
