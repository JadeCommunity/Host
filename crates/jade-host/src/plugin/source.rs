use std::borrow::Cow;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

/// A file of a plugin that the host program carries in memory.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedFile<'a> {
	path: &'a str,
	contents: &'a [u8],
}

impl<'a> EmbeddedFile<'a> {
	/// A file at `path`, relative to the root of the plugin, with its `contents`.
	#[must_use]
	pub const fn new(path: &'a str, contents: &'a [u8]) -> Self {
		return Self { path, contents };
	}

	/// The path of the file, relative to the root of the plugin.
	#[must_use]
	pub const fn path(&self) -> &'a str {
		return self.path;
	}

	/// What the file holds.
	#[must_use]
	pub const fn contents(&self) -> &'a [u8] {
		return self.contents;
	}
}

/// A plugin that the host program carries in memory: its manifest and the
/// files the manifest names, such as its server or its component (D-0084).
///
/// It loads with the same checks as a plugin in a folder, and it comes
/// approved (D-0034).
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedPlugin<'a> {
	name: &'a str,
	manifest: &'a str,
	files: &'a [EmbeddedFile<'a>],
}

impl<'a> EmbeddedPlugin<'a> {
	/// A plugin with the text of its `plugin.toml` and its other files. `name`
	/// tells the person which plugin failed when the manifest cannot be read.
	#[must_use]
	pub const fn new(name: &'a str, manifest: &'a str, files: &'a [EmbeddedFile<'a>]) -> Self {
		return Self { name, manifest, files };
	}

	/// The name that the failures of this plugin show.
	#[must_use]
	pub const fn name(&self) -> &'a str {
		return self.name;
	}

	/// The text of the `plugin.toml`.
	#[must_use]
	pub const fn manifest(&self) -> &'a str {
		return self.manifest;
	}

	/// The files of the plugin besides the manifest.
	#[must_use]
	pub const fn files(&self) -> &'a [EmbeddedFile<'a>] {
		return self.files;
	}
}

/// Where a plugin came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginOrigin {
	/// A folder of the plugin directory.
	Folder(PathBuf),

	/// A default plugin that the host program carries, with its name.
	Embedded(String),
}

impl PluginOrigin {
	/// Whether the plugin comes approved. Default plugins do (D-0034).
	#[must_use]
	pub const fn is_approved(&self) -> bool {
		return matches!(self, Self::Embedded(_));
	}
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
