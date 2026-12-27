//! What a plugin answers about the changes of a session (T-0242).

use super::question::AskError;
use jade_protocol::ChangedFiles;
use jade_protocol::ChangesAnswer;

/// The longest answer about what changed, in bytes.
const ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// How many repositories an answer has at most, and how many files each of its lists.
const REPOSITORIES: usize = 100;
const FILES: usize = 1000;

/// The longest change of one file that a client gets, in bytes.
pub(super) const PATCH_BYTES: usize = 4 * 1024 * 1024;

/// Reads the answer about what changed, within the bounds of the host.
pub(super) fn read_answer(text: &str) -> Result<ChangesAnswer, AskError> {
	if text.len() > ANSWER_BYTES {
		return Err(AskError::Invalid(format!("it has more than {ANSWER_BYTES} bytes")));
	}

	let mut answer: ChangesAnswer =
		serde_json::from_str(text).map_err(|error| return AskError::Invalid(error.to_string()))?;

	answer.repositories.truncate(REPOSITORIES);

	for repository in &mut answer.repositories {
		cut(&mut repository.edited);

		if let Some(others) = &mut repository.others {
			cut(others);
		}
	}

	return Ok(answer);
}

fn cut(files: &mut ChangedFiles) {
	files.files.truncate(FILES);
	files.files.shrink_to_fit();
}
