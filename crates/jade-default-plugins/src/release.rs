use crate::Error;
use serde::Deserialize;
use std::fs;
use std::path::Path;

/// The release of Plugins that `jade` carries, as `default-plugins.toml` pins it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
	/// The version of the release, whose tag has a `v` before it.
	pub version: String,

	/// The plugins that `jade` carries. The release can have others.
	#[serde(rename = "plugin")]
	pub plugins: Vec<PinnedPlugin>,
}

/// A default plugin and the archive that the release has for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedPlugin {
	pub identifier: String,

	/// The SHA-256 of the archive, in lowercase hexadecimal, as `SHA256SUMS` of the release has it.
	pub sha256: String,
}

impl Release {
	/// Reads the file that pins the release.
	///
	/// # Errors
	///
	/// Fails when the file cannot be read, or has something that this crate does not know.
	pub fn read(path: &Path) -> Result<Self, Error> {
		let text = fs::read_to_string(path).map_err(|source| return Error::io("read", path, source))?;

		return toml::from_str(&text)
			.map_err(|source| return Error::Release { path: path.to_path_buf(), detail: source.to_string() });
	}
}
