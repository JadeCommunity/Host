use super::Method;
use super::error::method_error;
use crate::FoundFile;
use crate::ProjectIdentifier;
use crate::SessionIdentifier;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// `session/search_files`: the files and the folders where a session works, for a
/// mention in its next prompt (T-0168).
///
/// They are those in the folder of the session, and those of the worktrees outside of it
/// that the session got or in which it edited files. What git ignores is not among them. The files that
/// the session edited come first, then the rest of the worktrees that it works in, and
/// the worktrees of others last.
#[derive(Debug, Clone, Copy)]
pub struct SessionSearchFiles;

impl Method for SessionSearchFiles {
	const NAME: &'static str = "session/search_files";
	const CHANGES_STATE: bool = false;

	type Parameters = SessionSearchFilesParameters;
	type Result = FileSearchResult;
	type Error = SessionSearchFilesError;
}

/// The parameters of `session/search_files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchFilesParameters {
	pub session: SessionIdentifier,

	/// Parts of the path, in any order, with spaces between them. One part alone also
	/// finds a path that has its letters apart from each other. Without any part, the
	/// result starts at the files that the session edited and at the top of the folder.
	pub query: String,
}

method_error! {
	/// The errors of `session/search_files`.
	pub enum SessionSearchFilesError {
		SessionNotFound,
	}
}

/// `project/search_files`: the files and the folders of a project, for a mention in the
/// first prompt of a new session.
#[derive(Debug, Clone, Copy)]
pub struct ProjectSearchFiles;

impl Method for ProjectSearchFiles {
	const NAME: &'static str = "project/search_files";
	const CHANGES_STATE: bool = false;

	type Parameters = ProjectSearchFilesParameters;
	type Result = FileSearchResult;
	type Error = ProjectSearchFilesError;
}

/// The parameters of `project/search_files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSearchFilesParameters {
	pub project: ProjectIdentifier,

	/// As in [`SessionSearchFilesParameters`].
	pub query: String,
}

method_error! {
	/// The errors of `project/search_files`.
	pub enum ProjectSearchFilesError {
		ProjectNotFound,
	}
}

/// What a search of files found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchResult {
	/// The first of them, the best one first, and at most 50.
	pub files: Vec<FoundFile>,

	/// How many there are in all.
	pub total: usize,

	/// Whether the host still reads the folder, so that the same search can find more a
	/// moment later.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub reading: bool,
}
