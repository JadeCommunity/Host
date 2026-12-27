use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// What a path names.
	pub enum FileKind {
		/// A file.
		File = "file",

		/// A folder.
		Folder = "folder",
	}
}

/// A file or a folder that the text of a person names (T-0168).
///
/// The text has it as [`mention_text`] writes it, which is what the agent gets. This
/// says where that stands, so that a client shows it as a mention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileMention {
	/// The path, relative to the folder where the agent of the session runs. One of a
	/// worktree outside of that folder is absolute.
	pub path: String,

	pub kind: FileKind,

	/// Where the mention starts in the text, with its `@`, in UTF-16 code units, as
	/// JavaScript and the text fields of Apple count.
	pub start: usize,

	/// Where it ends.
	pub end: usize,
}

/// A file or a folder that a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
	/// The path, as a [`FileMention`] has it.
	pub path: String,

	pub kind: FileKind,

	/// What a text says to mention it, as [`mention_text`] writes it.
	pub mention: String,

	/// Whether the agent of the session said that it edited the file.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub changed: bool,
}

/// How a text mentions the file or the folder at `path`: with an `@` before the path,
/// in quotation marks when the path has more than letters, digits and `/._-`.
///
/// Both agents read that. Claude Code brings the content of the file, and lists a
/// folder. Pi reads the file with its tool. Nothing for a path that no text can name,
/// because it has a quotation mark or a control character.
#[must_use]
pub fn mention_text(path: &str, kind: &FileKind) -> Option<String> {
	if path.is_empty() || path.contains(|character: char| return character == '"' || character.is_control()) {
		return None;
	}

	let end = match kind {
		FileKind::Folder => "/",
		_ => "",
	};

	let is_plain = path
		.bytes()
		.all(|byte| return byte.is_ascii_alphanumeric() || b"/._-".contains(&byte));

	// Claude Code takes a sign at the end of a path for one of the sentence.
	let ends_in_word = path.ends_with(|character: char| return character.is_ascii_alphanumeric() || character == '_');

	if is_plain && ends_in_word {
		return Some(format!("@{path}{end}"));
	}

	return Some(format!("@\"{path}{end}\""));
}
