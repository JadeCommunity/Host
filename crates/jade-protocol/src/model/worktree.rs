use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_union! {
	/// Where a new session works in one repository of its project, when that is not the
	/// folder of the project itself (D-0175).
	#[derive(Eq)]
	pub enum WorktreeChoice(tag = "type") {
		/// A worktree that Jade makes for the session.
		New(NewWorktree) = "new",

		/// A worktree that is there already. Jade never takes it away.
		Existing(ExistingWorktree) = "existing",
	}
}

/// A worktree that Jade makes, at `Worktrees/<repository>/<branch>` beside the first
/// folder of the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewWorktree {
	/// The absolute path of the repository: the folder of the project or one around it, or
	/// a repository inside of it.
	pub repository: String,

	/// The name of the branch. One that exists goes on in the worktree. Otherwise it
	/// starts where the first folder of the repository is now.
	pub branch: String,
}

/// A worktree that is there already.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExistingWorktree {
	/// The absolute path of the worktree, which is not the first folder of its repository.
	pub folder: String,
}

open_enum! {
	/// How far a worktree of a session is.
	pub enum WorktreeState {
		/// Its command runs, or is about to. A prompt waits for it.
		Making = "making",

		/// The session can work in it.
		Ready = "ready",

		/// It could not be made, and the error of the session says why. The next prompt
		/// tries again.
		Failed = "failed",
	}
}

/// A worktree in which a session works.
///
/// The agent runs inside of the worktree of the repository that has the folder of the
/// project. With worktrees of other repositories it stays in the folder of the project,
/// and the first prompt that it gets names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorktree {
	/// The first folder of the repository, from which its worktrees come.
	pub repository: String,

	/// The absolute path of the worktree.
	pub folder: String,

	/// The branch of the worktree. Left out, it had none when the session took it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,

	/// Whether Jade makes the worktree. Otherwise it was there before the session.
	pub made_by_jade: bool,

	pub state: WorktreeState,

	/// Whether what prepares the worktree may not have finished: its command failed or was
	/// interrupted after it had made the worktree, and the session took what was there. The
	/// agent hears of it too.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub incomplete: bool,
}

/// The most bytes that the host keeps of what the command of a worktree prints.
pub const WORKTREE_OUTPUT_LIMIT: usize = 64 * 1024;

/// What the command of a worktree printed, on both of its streams, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeOutput {
	/// The end of it, with at most [`WORKTREE_OUTPUT_LIMIT`] bytes. Bytes that are no text
	/// are replaced.
	pub text: String,

	/// Whether something came before the text.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub truncated: bool,
}

open_enum! {
	/// Why a session cannot start with a worktree that a client chose.
	pub enum WorktreeProblem {
		/// The session has no project.
		NoProject = "noProject",

		/// The host does not find git.
		GitMissing = "gitMissing",

		/// The folder is not the top folder of a repository.
		NotARepository = "notARepository",

		/// The repository is a submodule, whose worktrees git keeps in another one.
		Submodule = "submodule",

		/// The repository does not have the folder of the project and is not inside of it.
		OutsideProject = "outsideProject",

		/// Another choice has the same repository.
		RepositoryRepeated = "repositoryRepeated",

		/// The repository has no commit from which a branch can start.
		NoCommit = "noCommit",

		/// Git takes no branch of this name.
		BranchInvalid = "branchInvalid",

		/// Another folder has the branch, which git allows once.
		BranchInUse = "branchInUse",

		/// Something else is where the worktree would go.
		PlaceTaken = "placeTaken",

		/// The folder is not a worktree, or it is the first folder of its repository.
		NotAWorktree = "notAWorktree",

		/// This host does not know the kind of the choice.
		ChoiceUnknown = "choiceUnknown",
	}
}
