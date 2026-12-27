use crate::environment::HostEnvironment;
use crate::process::RunLimits;
use crate::process::run;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Git answers these questions from a few files, also in a large repository.
const LIMITS: RunLimits = RunLimits { timeout: Duration::from_secs(10), output_bytes: 1024 * 1024 };

/// The variables that would move git to another repository. A host that a hook started has
/// them.
const REPOSITORY_VARIABLES: [&str; 5] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX"];

/// Why git locked a worktree that it did not finish.
const UNFINISHED: &str = "initializing";

/// What the host asks git about repositories and their worktrees.
///
/// Every question that git answers with an error, or not in time, has no answer here.
#[derive(Debug, Clone)]
pub struct Git<'environment> {
	program: PathBuf,
	environment: &'environment HostEnvironment,
}

/// The repository of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
	/// The top folder of the files, which can be that of a worktree.
	pub top: PathBuf,

	/// Where git keeps the repository. All its worktrees have the same.
	pub shared: PathBuf,
}

/// A worktree as git lists it. The first one of a list is the first folder of the
/// repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListedWorktree {
	pub folder: PathBuf,
	pub branch: Option<String>,

	/// Whether git began to make it and did not finish.
	pub unfinished: bool,
}

impl<'environment> Git<'environment> {
	/// The git on the `PATH` of `environment`, when there is one.
	pub fn find(environment: &'environment HostEnvironment) -> Option<Self> {
		let program = environment.find_program("git")?;

		return Some(Self { program, environment });
	}

	/// The repository that has `folder`, unless it has no files of its own.
	pub async fn repository_of(&self, folder: &Path) -> Option<Repository> {
		let answer = self
			.ask(folder, &["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"])
			.await?;
		let (top, shared) = answer.trim_end_matches('\n').split_once('\n')?;

		return Some(Repository { top: real_path(Path::new(top)), shared: real_path(Path::new(shared)) });
	}

	/// Whether the repository of `folder` is a submodule of another one.
	pub async fn is_submodule(&self, folder: &Path) -> bool {
		return self
			.ask(folder, &["rev-parse", "--show-superproject-working-tree"])
			.await
			.is_some_and(|answer| return !answer.trim().is_empty());
	}

	/// The worktrees of the repository of `folder`, its first folder first.
	pub async fn worktrees(&self, folder: &Path) -> Option<Vec<ListedWorktree>> {
		let answer = self.ask(folder, &["worktree", "list", "--porcelain", "-z"]).await?;

		return Some(read_worktrees(&answer));
	}

	/// Whether git takes `branch` as the name of a branch.
	pub async fn takes_branch(&self, folder: &Path, branch: &str) -> bool {
		// Git reads these two as an option and as the commit of the folder.
		if branch.starts_with('-') || branch == "HEAD" {
			return false;
		}

		return self.ask(folder, &["check-ref-format", &reference_of(branch)]).await.is_some();
	}

	pub async fn has_branch(&self, folder: &Path, branch: &str) -> bool {
		return self
			.ask(folder, &["show-ref", "--verify", "--quiet", &reference_of(branch)])
			.await
			.is_some();
	}

	/// Whether `folder` is at a commit, from which a branch can start.
	pub async fn has_commit(&self, folder: &Path) -> bool {
		return self
			.ask(folder, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
			.await
			.is_some();
	}

	/// Git in `folder`, with the environment of the agents. It waits for no person.
	pub fn command(&self, folder: &Path) -> Command {
		let mut command = Command::new(&self.program);
		self.prepare(&mut command, folder);

		return command;
	}

	/// Gives `command` the folder and the environment that git gets.
	pub fn prepare(&self, command: &mut Command, folder: &Path) {
		command
			.env_clear()
			.envs(self.environment.variables())
			.env("GIT_TERMINAL_PROMPT", "0")
			.current_dir(folder);

		for name in REPOSITORY_VARIABLES {
			command.env_remove(name);
		}
	}

	async fn ask(&self, folder: &Path, arguments: &[&str]) -> Option<String> {
		let mut command = self.command(folder);
		command
			.args(arguments)
			// A question must not take the lock that the commit of an agent needs.
			.env("GIT_OPTIONAL_LOCKS", "0")
			.stdout(Stdio::piped())
			.stderr(Stdio::null());

		let completed = run(command, LIMITS)
			.await
			.ok()
			.filter(|completed| return completed.status.success())?;

		return String::from_utf8(completed.standard_output).ok();
	}
}

/// `path` without symbolic links, or as it is when nothing is there.
pub fn real_path(path: &Path) -> PathBuf {
	return fs::canonicalize(path).unwrap_or_else(|_| return path.to_path_buf());
}

/// Whether nothing is at `folder`, or an empty folder. Git makes a worktree in either.
pub fn is_empty(folder: &Path) -> bool {
	return fs::read_dir(folder)
		.map_or_else(|_| return fs::symlink_metadata(folder).is_err(), |mut entries| return entries.next().is_none());
}

fn reference_of(branch: &str) -> String {
	return format!("refs/heads/{branch}");
}

/// Reads the list of `git worktree list --porcelain -z`: a record for each worktree, with
/// an empty line after it, and every line ends with a zero byte.
fn read_worktrees(answer: &str) -> Vec<ListedWorktree> {
	return answer
		.split("\0\0")
		.filter(|record| return !record.is_empty())
		.map(|record| {
			let mut worktree = ListedWorktree::default();

			for line in record.split('\0') {
				match line.split_once(' ') {
					Some(("worktree", folder)) => worktree.folder = real_path(Path::new(folder)),
					Some(("branch", reference)) => {
						worktree.branch = reference.strip_prefix("refs/heads/").map(str::to_owned);
					}
					Some(("locked", reason)) => worktree.unfinished = reason == UNFINISHED,
					_ => {}
				}
			}

			return worktree;
		})
		.collect();
}
