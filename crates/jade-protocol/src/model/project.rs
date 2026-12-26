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
}
