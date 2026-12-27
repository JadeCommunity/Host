use super::command::CommandLimits;
use super::command::Ending;
use super::command::Stop;
use super::command::StopReceiver;
use super::command::run_command;
use super::git::Git;
use super::git::is_empty;
use super::git::real_path;
use super::output::Output;
use std::fs;
use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;
use thiserror::Error;
use tokio::process::Command;

/// The shell of a command that a person wrote.
const SHELL: &str = "/bin/sh";

/// Makes one worktree.
#[derive(Debug, Clone)]
pub struct Maker<'a> {
	pub git: &'a Git<'a>,

	/// The folder of the project of the session.
	pub project: &'a Path,

	/// The command of the project, for a shell. Without it, it is `git worktree add`.
	pub command: Option<&'a str>,

	/// The first folder of the repository, in which the command runs.
	pub repository: &'a Path,

	/// Where the worktree goes.
	pub folder: &'a Path,
	pub branch: &'a str,

	pub limits: CommandLimits,
}

/// What is at the place of a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
	/// Nothing, or an empty folder.
	Free,

	/// A worktree of the repository, with its branch.
	Worktree { branch: Option<String> },

	/// A worktree of the repository that git did not finish.
	Unfinished,

	/// Something that is no worktree of the repository.
	Taken,
}

/// Why there is no worktree.
#[derive(Debug, Error)]
pub enum NotMade {
	#[error("something else is there")]
	PlaceTaken,

	#[error("git began it and did not finish. Take it away with git, and send the message again")]
	Unfinished,

	#[error("git is not on the host's PATH")]
	GitMissing,

	#[error("{0}")]
	Folder(#[source] io::Error),

	#[error("the command could not start: {0}")]
	NotStarted(#[source] io::Error),

	#[error("{}", describe_exit(*.0))]
	Failed(ExitStatus),

	#[error("the command did not end within {} seconds", .0.as_secs_f64())]
	TimedOut(Duration),

	#[error("the command ended well, and git has no worktree there")]
	NothingMade,

	#[error("it was stopped")]
	Unwanted,

	#[error("the host stops")]
	HostStopping,

	#[error("its project is gone")]
	ProjectGone,

	#[error("the host could not save it: {0}")]
	NotSaved(String),
}

impl NotMade {
	/// A word for the log of the host.
	pub const fn as_str(&self) -> &'static str {
		return match self {
			Self::PlaceTaken => "place-taken",
			Self::Unfinished => "unfinished",
			Self::GitMissing => "git-missing",
			Self::Folder(_) => "folder",
			Self::NotStarted(_) => "not-started",
			Self::Failed(_) => "failed",
			Self::TimedOut(_) => "timed-out",
			Self::NothingMade => "nothing-made",
			Self::Unwanted => "unwanted",
			Self::HostStopping => "host-stopping",
			Self::ProjectGone => "project-gone",
			Self::NotSaved(_) => "not-saved",
		};
	}
}

impl Maker<'_> {
	/// What is where the worktree goes.
	pub async fn look(&self) -> Place {
		let real = real_path(self.folder);
		let listed = self.git.worktrees(self.repository).await.unwrap_or_default();

		// Git keeps the entry of a worktree whose folder somebody deleted.
		if let Some(worktree) = listed.into_iter().find(|worktree| return worktree.folder == real)
			&& self.folder.is_dir()
		{
			return if worktree.unfinished { Place::Unfinished } else { Place::Worktree { branch: worktree.branch } };
		}

		return if is_empty(self.folder) { Place::Free } else { Place::Taken };
	}

	/// Runs the command, and returns the branch of the worktree that it made. The caller
	/// looked before, and the place is free.
	///
	/// # Errors
	///
	/// Fails when the command does, when it does not end in time, when `stop` ends it, and
	/// when git has no worktree there afterwards. What the command left stays.
	pub async fn make(&self, output: Output, stop: &mut StopReceiver) -> Result<Option<String>, NotMade> {
		if let Some(parent) = self.folder.parent() {
			fs::create_dir_all(parent).map_err(NotMade::Folder)?;
		}

		let command = self.command().await;

		match run_command(command, output, self.limits, stop)
			.await
			.map_err(NotMade::NotStarted)?
		{
			Ending::Exited(status) if status.success() => {}
			Ending::Exited(status) => return Err(NotMade::Failed(status)),
			Ending::TimedOut => return Err(NotMade::TimedOut(self.limits.duration)),
			Ending::Stopped(Stop::Unwanted) => return Err(NotMade::Unwanted),
			Ending::Stopped(Stop::HostStopping) => return Err(NotMade::HostStopping),
		}

		return match self.look().await {
			Place::Worktree { branch } => Ok(branch),
			Place::Unfinished => Err(NotMade::Unfinished),
			Place::Free | Place::Taken => Err(NotMade::NothingMade),
		};
	}

	async fn command(&self) -> Command {
		let exists = self.git.has_branch(self.repository, self.branch).await;

		let Some(text) = self.command else {
			let mut command = self.git.command(self.repository);
			command.args(["worktree", "add"]);

			if exists {
				command.arg(self.folder).arg(self.branch);
			} else {
				command.args(["-b", self.branch]).arg(self.folder);
			}

			return command;
		};

		let mut command = Command::new(SHELL);
		self.git.prepare(&mut command, self.repository);
		command
			.args(["-c", text])
			.env("JADE_REPOSITORY", self.repository)
			.env("JADE_BRANCH", self.branch)
			.env("JADE_BRANCH_EXISTS", if exists { "true" } else { "false" })
			.env("JADE_WORKTREE", self.folder)
			.env("JADE_PROJECT", self.project);

		return command;
	}
}

fn describe_exit(status: ExitStatus) -> String {
	return status.code().map_or_else(
		|| return "a signal ended the command".to_owned(),
		|code| return format!("the command ended with the exit code {code}"),
	);
}
