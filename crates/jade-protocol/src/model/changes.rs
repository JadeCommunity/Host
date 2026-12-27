use crate::Icon;
use crate::PluginIdentifier;
use crate::SessionIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// What a view shows. The plugin gives the data and the client draws it, so a
	/// client shows only the kinds that it knows (D-0175).
	pub enum ViewKind {
		/// What changed on the disk where a session works. Its data comes on the topics
		/// `changes/<plugin>/<comparison>/<session>`.
		Changes = "changes",
	}
}

/// A view that a plugin declares, which a client can open beside a session. A plugin
/// has at most one of each kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct View {
	pub plugin: PluginIdentifier,
	pub kind: ViewKind,

	/// The name of the view, for the person.
	pub name: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<Icon>,
}

/// What the list of the sessions shows of the changes of one, compared with the main
/// branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangeMarks {
	/// The lines that the session added and removed. What others changed in a folder
	/// that it shares does not count.
	pub lines_added: u64,
	pub lines_removed: u64,

	/// The branch on which the session works, when it is one that the row can name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,

	/// In how many worktrees the session works. Left out for none.
	#[serde(default, skip_serializing_if = "is_zero")]
	pub worktrees: u64,
}

/// The update of kind `views/marks`: what the list of the sessions shows of one
/// replaces what it showed before from the same plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionMarks {
	pub plugin: PluginIdentifier,
	pub session: SessionIdentifier,

	/// Left out when the plugin says nothing of the session any more.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub marks: Option<ChangeMarks>,
}

/// The update of kind `views/snapshot`: every view and every mark, which replace those
/// that the client had. It comes when a view comes or goes. One whose plugin is off or
/// did not load is not there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ViewsSnapshot {
	pub views: Vec<View>,

	/// The sessions that have marks.
	pub marks: Vec<SessionMarks>,
}

open_enum! {
	/// What the files on the disk are compared with.
	pub enum Comparison {
		/// Everything that a branch has more than the main one, committed or not. On the
		/// main branch itself, what is not committed or not pushed.
		MainBranch = "mainBranch",

		/// What is not committed.
		Uncommitted = "uncommitted",
	}
}

open_enum! {
	/// How a file changed.
	pub enum FileChange {
		/// The file is new, also when nobody added it to a commit yet.
		Added = "added",

		/// The content or the mode of the file changed.
		Modified = "modified",

		/// The file is gone.
		Deleted = "deleted",

		/// The file has another path, and maybe another content.
		Renamed = "renamed",
	}
}

/// A file that changed, without its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
	/// The path of the file in its repository.
	pub path: String,

	/// The path that a renamed file had.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub old_path: Option<String>,

	pub change: FileChange,
	pub lines_added: u64,
	pub lines_removed: u64,

	/// Whether the content is no text, so that it has no lines.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub binary: bool,
}

/// Files that changed, with their numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFiles {
	/// The files, up to 1000 of them.
	pub files: Vec<ChangedFile>,

	/// How many files changed, with those that the list leaves out. So do the lines.
	pub count: u64,
	pub lines_added: u64,
	pub lines_removed: u64,
}

/// A repository, or a worktree of one, in which a session works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangedRepository {
	/// The absolute path of the folder on the host. It tells the repositories of a
	/// session apart.
	pub folder: String,

	/// The name of the repository, for the person.
	pub name: String,

	/// The branch, or nothing when the folder is on none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,

	/// Whether the folder is a worktree beside the first one of the repository.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub is_worktree: bool,

	/// What the files are compared with here, such as `main`.
	pub compared_with: String,

	/// What the session changed: everything in a folder that it has for itself, and in
	/// one that it shares the files that its agent said it edited.
	pub edited: ChangedFiles,

	/// The other changes in a folder that the session shares. Nobody can say who made
	/// them.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub others: Option<ChangedFiles>,
}

/// The update of kind `changes/snapshot`: what a plugin says about the changes of a
/// session. Each one replaces the one before whole, and the sequence number of the topic
/// says which one is newer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangesSnapshot {
	/// Left out until the plugin answered for the first time. Empty when the session
	/// works in no repository.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub repositories: Option<Vec<ChangedRepository>>,

	/// Why the plugin could not say it the last time, for the person. The repositories
	/// are then from the time before.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub problem: Option<String>,
}

/// What a plugin answers when the host asks what changed (`changes.answer-look` in
/// `wit/host.wit`). A client gets the marks in [`SessionMarks`] and the repositories in
/// [`ChangesSnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesAnswer {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub marks: Option<ChangeMarks>,

	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub repositories: Vec<ChangedRepository>,
}

/// The change of a file as git writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilePatch {
	/// The patch in the unified format. Bytes that are not UTF-8 are replaced.
	pub patch: String,
}

/// The change of a file that has no text to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoPatch {}

open_union! {
	/// The change of one file.
	#[derive(Eq)]
	pub enum ChangedContent(tag = "type") {
		/// The change.
		Patch(FilePatch) = "patch",

		/// The content is no text.
		Binary(NoPatch) = "binary",

		/// The change is longer than 4 MiB.
		TooLarge(NoPatch) = "tooLarge",

		/// The file does not differ any more, or is gone since the list was made.
		Gone(NoPatch) = "gone",
	}
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
const fn is_zero(count: &u64) -> bool {
	return *count == 0;
}
