use std::borrow::Cow;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

/// A file of a plugin that the host program carries in memory.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedFile<'a> {
	/// The path of the file, relative to the root of the plugin.
	pub path: &'a str,

	/// What the file holds.
	pub contents: &'a [u8],
}

/// A plugin that the host program carries in memory: its manifest and the
/// files the manifest names, such as its server or its component (D-0084).
///
/// It loads with the same checks as a plugin in a folder, and it comes
/// approved (D-0034).
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedPlugin<'a> {
	/// The name that the failures of this plugin show, so that the person knows
	/// which one failed when the manifest cannot be read.
	pub name: &'a str,

	/// The text of the `plugin.toml`.
	pub manifest: &'a str,

	/// The files of the plugin besides the manifest.
	pub files: &'a [EmbeddedFile<'a>],
}

/// Where a plugin came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginOrigin {
	/// A folder of the plugin directory.
	Folder(PathBuf),

	/// A default plugin that the host program carries, with its name.
	Embedded(String),
}

impl fmt::Display for PluginOrigin {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return match self {
			Self::Folder(path) => write!(formatter, "{}", path.display()),
			Self::Embedded(name) => write!(formatter, "default plugin {name}"),
		};
	}
}

/// The files of one plugin, wherever they are. Loading reads a plugin through
/// it, so a plugin in a folder and one in memory go through the same checks.
#[derive(Clone, Copy)]
pub(super) enum PluginFiles<'a> {
	Folder(&'a Path),
	Embedded(&'a [EmbeddedFile<'a>]),
}

impl PluginFiles<'_> {
	/// The path to show for the file `relative` when it cannot be read.
	pub(super) fn describe(&self, relative: &Path) -> PathBuf {
		return match self {
			Self::Folder(folder) => folder.join(relative),
			Self::Embedded(_) => relative.to_path_buf(),
		};
	}

	/// Reads the file `relative` to the root of the plugin.
	pub(super) fn read(&self, relative: &Path) -> io::Result<Cow<'_, [u8]>> {
		return match self {
			Self::Folder(folder) => fs::read(folder.join(relative)).map(Cow::Owned),
			Self::Embedded(files) => files
				.iter()
				.find(|file| return Path::new(file.path) == relative)
				.map(|file| return Cow::Borrowed(file.contents))
				.ok_or_else(|| return io::Error::new(io::ErrorKind::NotFound, "the file is not in the binary")),
		};
	}
}
