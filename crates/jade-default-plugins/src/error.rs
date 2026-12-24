use std::io;
use std::path::Path;
use std::path::PathBuf;

/// Why the default plugins are not there. Each one names the plugin, or the file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// `default-plugins.toml` cannot be understood.
	#[error("cannot read the default plugins of {}: {detail}", path.display())]
	Release { path: PathBuf, detail: String },

	/// An archive does not have the hash that is pinned.
	#[error(
		"the archive of the default plugin {plugin} at {place} has the SHA-256 {found}, and default-plugins.toml pins {pinned}"
	)]
	WrongHash { plugin: String, place: String, found: String, pinned: String },

	/// The archive is not on this computer and could not be downloaded.
	#[error(
		"cannot download the default plugin {plugin} from {address}: {reason}. A build needs a network once for each release of Plugins. To build with other archives, name their folder in JADE_PLUGIN_ARCHIVES"
	)]
	Download { plugin: String, address: String, reason: String },

	/// A file or a folder could not be read or written.
	#[error("cannot {action} {}: {source}", path.display())]
	Io {
		action: &'static str,
		path: PathBuf,
		#[source]
		source: io::Error,
	},
}

impl Error {
	pub(crate) fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
		return Self::Io { action, path: path.to_path_buf(), source };
	}
}
