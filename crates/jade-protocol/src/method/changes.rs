use super::Method;
use super::error::method_error;
use crate::ChangedContent;
use crate::Comparison;
use crate::PluginIdentifier;
use crate::SessionIdentifier;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// `changes/refresh`: looks again at the changes of a session, because the person asks
/// or comes back to the window.
///
/// It returns at once, and what is new comes on the topic
/// with the same members in its name. Without a client on that topic it does nothing.
#[derive(Debug, Clone, Copy)]
pub struct ChangesRefresh;

impl Method for ChangesRefresh {
	const NAME: &'static str = "changes/refresh";
	const CHANGES_STATE: bool = false;

	type Parameters = ChangesParameters;
	type Result = ();
	type Error = ChangesRefreshError;
}

/// Which changes a client means: those that a view shows of a session, compared with
/// something.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangesParameters {
	/// The plugin of the view.
	pub plugin: PluginIdentifier,
	pub session: SessionIdentifier,
	pub comparison: Comparison,
}

method_error! {
	/// The errors of `changes/refresh`.
	pub enum ChangesRefreshError {
		SessionNotFound,
		ViewNotFound,
	}
}

/// `changes/read_file`: the change of one file as it is now.
#[derive(Debug, Clone, Copy)]
pub struct ChangesReadFile;

impl Method for ChangesReadFile {
	const NAME: &'static str = "changes/read_file";
	const CHANGES_STATE: bool = false;

	type Parameters = ChangesReadFileParameters;
	type Result = ChangesReadFileResult;
	type Error = ChangesReadFileError;
}

/// The parameters of `changes/read_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangesReadFileParameters {
	#[serde(flatten)]
	pub changes: ChangesParameters,

	/// The `folder` of the repository.
	pub repository: String,

	/// The `path` of the file, and its `oldPath` when it has one.
	pub path: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub old_path: Option<String>,
}

/// The result of `changes/read_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangesReadFileResult {
	pub content: ChangedContent,
}

method_error! {
	/// The errors of `changes/read_file`.
	pub enum ChangesReadFileError {
		SessionNotFound,
		ViewNotFound,
		ViewFailed,
	}
}
