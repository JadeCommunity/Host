//! What a plugin answers about repositories and their worktrees (T-0248).

use super::question::AskError;
use jade_protocol::ProjectRepositories;
use jade_protocol::WorktreeCheck;
use serde::de::DeserializeOwned;

/// The longest answer, in bytes.
const ANSWER_BYTES: usize = 1024 * 1024;

/// How many repositories an answer has at most, how many worktrees each of them, and how
/// many paths a reason to keep a worktree.
const REPOSITORIES: usize = 100;
const WORKTREES: usize = 500;
const PATHS: usize = 20;

/// Reads the answer about the repositories of a project, within the bounds of the host.
pub(super) fn read_repositories(text: &str) -> Result<ProjectRepositories, AskError> {
	let mut answer: ProjectRepositories = read(text)?;

	answer.repositories.truncate(REPOSITORIES);

	for repository in &mut answer.repositories {
		repository.worktrees.truncate(WORKTREES);
	}

	return Ok(answer);
}

/// Reads the answer about what would be lost with a worktree.
pub(super) fn read_check(text: &str) -> Result<WorktreeCheck, AskError> {
	let mut answer: WorktreeCheck = read(text)?;

	// The count of a reason says how many there are.
	for hold in &mut answer.holds {
		hold.paths.truncate(PATHS);
	}

	return Ok(answer);
}

fn read<Answer>(text: &str) -> Result<Answer, AskError>
where
	Answer: DeserializeOwned,
{
	if text.len() > ANSWER_BYTES {
		return Err(AskError::Invalid(format!("it has more than {ANSWER_BYTES} bytes")));
	}

	return serde_json::from_str(text).map_err(|error| return AskError::Invalid(error.to_string()));
}
