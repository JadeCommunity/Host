use crate::ProjectIdentifier;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The most characters that the name of an icon or of a color has.
pub const MARK_NAME_LIMIT: usize = 64;

/// Whether `name` is written as the name of an icon or of a color.
///
/// It has lowercase letters, digits and hyphens, at least one of them and at
/// most [`MARK_NAME_LIMIT`]. No client has to know an icon or a color of the
/// name.
#[must_use]
pub fn is_mark_name(name: &str) -> bool {
	return (1..=MARK_NAME_LIMIT).contains(&name.len())
		&& name
			.bytes()
			.all(|byte| return byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
}

/// The most bytes that a command of a project has. A system takes only so many in one
/// argument, and Linux the fewest, with 128 KiB.
pub const PROJECT_COMMAND_LIMIT: usize = 16 * 1024;

/// What a person chose for the worktrees of the sessions of a project (D-0175).
///
/// The host keeps the choice of [`new_worktree`](Self::new_worktree) and does not
/// follow it by itself: `session/create` says where a session works.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWorktrees {
	/// Whether a client offers a new worktree first when a person starts a session.
	/// Otherwise it offers the folder of the project. In a folder with several
	/// repositories the person still marks which ones.
	pub new_worktree: bool,

	/// The command that makes a worktree, for a shell. Left out, it is `git worktree`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub create_command: Option<String>,

	/// The command that takes a worktree away, for a shell. Left out, it is
	/// `git worktree`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remove_command: Option<String>,
}

/// A folder that a person added, to which sessions belong (D-0045).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Project {
	pub identifier: ProjectIdentifier,

	/// The name of the project, for the person. It starts as the name of the
	/// folder.
	pub name: String,

	/// The absolute path of the folder on the host.
	pub folder: String,

	/// Whether the folder still exists. No session starts in a project whose
	/// folder is gone (T-0024).
	pub folder_exists: bool,

	/// The name of the icon in the mark of the project. The clients decide which
	/// icons there are, so the host does not know whether one has the name. Left
	/// out, nobody chose one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<String>,

	/// The name of the color of the mark. The clients decide which colors there
	/// are, and how each one looks. Left out, nobody chose one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub color: Option<String>,

	/// How the sessions of the project get their worktrees.
	#[serde(default)]
	pub worktrees: ProjectWorktrees,
}
