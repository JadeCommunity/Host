use super::git::Git;
use super::git::ListedWorktree;
use super::git::Repository;
use super::git::is_empty;
use super::git::real_path;
use jade_protocol::ExistingWorktree;
use jade_protocol::NewWorktree;
use jade_protocol::SessionWorktree;
use jade_protocol::WorktreeChoice;
use jade_protocol::WorktreeProblem;
use jade_protocol::WorktreeState;
use jade_protocol::method::reason::WorktreeNotPossible;
use std::path::Path;
use std::path::PathBuf;

/// The folder beside a repository that holds its worktrees.
const WORKTREES_FOLDER: &str = "Worktrees";

/// Where a new session works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
	/// The folder in which its agent runs.
	pub folder: PathBuf,

	pub worktrees: Vec<SessionWorktree>,
}

/// A choice that is possible, as the plan needs it.
struct Checked {
	worktree: SessionWorktree,
	repository: Repository,
}

/// Checks `choices` for a new session of the project in `project`. It changes nothing.
///
/// The agent runs inside of the worktree of the repository that has the folder of the
/// project, at the same place in it. Without one, it runs in the folder of the project.
///
/// # Errors
///
/// Fails with the first choice that is not possible.
pub async fn plan(git: &Git<'_>, project: &Path, choices: &[WorktreeChoice]) -> Result<Plan, WorktreeNotPossible> {
	let real_project = real_path(project);
	let around = git.repository_of(project).await;

	let mut folder = project.to_path_buf();
	let mut checked: Vec<Checked> = Vec::with_capacity(choices.len());

	for choice in choices {
		let refuse = |problem| return WorktreeNotPossible { folder: named_by(choice), problem };

		let next = check(git, choice).await.map_err(refuse)?;
		let shared = &next.repository.shared;

		if checked.iter().any(|earlier| return earlier.repository.shared == *shared) {
			return Err(refuse(WorktreeProblem::RepositoryRepeated));
		}

		match around.as_ref().filter(|around| return around.shared == *shared) {
			Some(around) => {
				let place = real_project.strip_prefix(&around.top).unwrap_or_else(|_| return Path::new(""));

				// Joining nothing would leave a slash at the end.
				folder = Path::new(&next.worktree.folder)
					.components()
					.chain(place.components())
					.collect();
			}
			None if Path::new(&next.worktree.repository).starts_with(&real_project) => {}
			None => return Err(refuse(WorktreeProblem::OutsideProject)),
		}

		checked.push(next);
	}

	let worktrees = checked.into_iter().map(|checked| return checked.worktree).collect();

	return Ok(Plan { folder, worktrees });
}

/// What a client calls the choice.
fn named_by(choice: &WorktreeChoice) -> String {
	return match choice {
		WorktreeChoice::New(new) => new.repository.clone(),
		WorktreeChoice::Existing(existing) => existing.folder.clone(),
		WorktreeChoice::Unknown(_) => String::new(),
	};
}

async fn check(git: &Git<'_>, choice: &WorktreeChoice) -> Result<Checked, WorktreeProblem> {
	return match choice {
		WorktreeChoice::New(new) => check_new(git, new).await,
		WorktreeChoice::Existing(existing) => check_existing(git, existing).await,
		WorktreeChoice::Unknown(_) => Err(WorktreeProblem::ChoiceUnknown),
	};
}

async fn check_new(git: &Git<'_>, choice: &NewWorktree) -> Result<Checked, WorktreeProblem> {
	let NewWorktree { repository, branch } = choice;
	let repository = top_folder(git, repository).await.ok_or(WorktreeProblem::NotARepository)?;

	if git.is_submodule(&repository.top).await {
		return Err(WorktreeProblem::Submodule);
	}

	let listed = git.worktrees(&repository.top).await.unwrap_or_default();
	let first = listed.first().ok_or(WorktreeProblem::NotARepository)?.folder.clone();

	if !git.takes_branch(&first, branch).await {
		return Err(WorktreeProblem::BranchInvalid);
	}

	if listed.iter().any(|worktree| return worktree.branch.as_ref() == Some(branch)) {
		return Err(WorktreeProblem::BranchInUse);
	}

	if !git.has_branch(&first, branch).await && !git.has_commit(&first).await {
		return Err(WorktreeProblem::NoCommit);
	}

	let folder = place_of(&first, branch).ok_or(WorktreeProblem::NotARepository)?;

	if !is_free(&folder, &listed) {
		return Err(WorktreeProblem::PlaceTaken);
	}

	let worktree = SessionWorktree {
		repository: written(&first).ok_or(WorktreeProblem::NotARepository)?,
		folder: written(&folder).ok_or(WorktreeProblem::NotARepository)?,
		branch: Some(branch.clone()),
		made_by_jade: true,
		state: WorktreeState::Making,
		incomplete: false,
	};

	return Ok(Checked { worktree, repository });
}

async fn check_existing(git: &Git<'_>, choice: &ExistingWorktree) -> Result<Checked, WorktreeProblem> {
	let repository = top_folder(git, &choice.folder).await.ok_or(WorktreeProblem::NotAWorktree)?;
	let mut listed = git.worktrees(&repository.top).await.unwrap_or_default().into_iter();
	let first = listed.next().ok_or(WorktreeProblem::NotAWorktree)?;

	let worktree = listed
		.find(|worktree| return worktree.folder == repository.top && !worktree.unfinished)
		.ok_or(WorktreeProblem::NotAWorktree)?;

	let worktree = SessionWorktree {
		repository: written(&first.folder).ok_or(WorktreeProblem::NotAWorktree)?,
		folder: written(&worktree.folder).ok_or(WorktreeProblem::NotAWorktree)?,
		branch: worktree.branch,
		made_by_jade: false,
		state: WorktreeState::Ready,
		incomplete: false,
	};

	return Ok(Checked { worktree, repository });
}

/// The repository whose top folder is `folder`, an absolute path.
async fn top_folder(git: &Git<'_>, folder: &str) -> Option<Repository> {
	let folder = Path::new(folder);

	if !folder.is_absolute() || !folder.is_dir() {
		return None;
	}

	let real = real_path(folder);

	return git
		.repository_of(folder)
		.await
		.filter(|repository| return repository.top == real);
}

/// Where the worktree of `branch` goes. A branch has no part that leads out of it, because
/// git takes none with `..`.
fn place_of(first: &Path, branch: &str) -> Option<PathBuf> {
	return worktrees_folder_of(first).map(|folder| return folder.join(branch));
}

/// The folder that holds the new worktrees of the repository whose first folder is `first`.
pub fn worktrees_folder_of(first: &Path) -> Option<PathBuf> {
	return Some(first.parent()?.join(WORKTREES_FOLDER).join(first.file_name()?));
}

/// Whether nothing is at `folder`, or an empty folder, and it is not inside of a worktree.
fn is_free(folder: &Path, listed: &[ListedWorktree]) -> bool {
	return is_empty(folder)
		&& !listed
			.iter()
			.skip(1)
			.any(|worktree| return folder.starts_with(&worktree.folder));
}

/// The path as a client can show it. One that is no text cannot be a choice.
fn written(path: &Path) -> Option<String> {
	return path.to_str().map(str::to_owned);
}
