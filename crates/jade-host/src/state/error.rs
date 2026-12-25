use std::io;
use std::path::Path;
use std::path::PathBuf;
use thiserror::Error;

/// A failure to open or migrate the state directory.
#[derive(Debug, Error)]
pub enum StateError {
	/// The directory was written by a newer host.
	#[error(
		"the state directory {} has version {found}, and this host supports up to version {supported}",
		path.display()
	)]
	NewerDirectory { path: PathBuf, found: u32, supported: u32 },

	/// The version file does not hold a version number.
	#[error("the version file {} is not valid: {content:?}", path.display())]
	InvalidVersion { path: PathBuf, content: String },

	/// No migration takes the directory forward from `from`.
	#[error("no migration from version {from}")]
	MissingMigration { from: u32 },

	/// A migration failed. The copy made before it is in `backups`.
	#[error("the migration from version {from} failed: {source}")]
	Migration {
		from: u32,
		#[source]
		source: io::Error,
	},

	/// Another host holds the lock of the state directory.
	#[error("another host holds the lock {}", path.display())]
	HostRunning { path: PathBuf },

	/// A process that is not a host kept a shared lock on the lock file.
	#[error("a process holds a shared lock on {} and did not release it within {seconds} seconds", path.display())]
	SharedLockHeld { path: PathBuf, seconds: u64 },

	/// A file or folder could not be read or written.
	#[error("{}: {source}", path.display())]
	Io {
		path: PathBuf,
		#[source]
		source: io::Error,
	},
}

impl StateError {
	pub(super) fn io(path: &Path, source: io::Error) -> Self {
		return Self::Io { path: path.to_path_buf(), source };
	}
}
