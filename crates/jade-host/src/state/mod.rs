//! The state directory (D-0046): a version number, the logs, and the
//! profiles. A newer host migrates an older directory forward and refuses a
//! newer one.
//!
//! ```text
//! <state directory>/
//!   version
//!   logs/
//!     plugins.log
//!   profiles/
//!     Default/
//!       session-folders/
//!   backups/
//!   listing/
//! ```
//!
//! `plugins.log` holds what the plugins log, and why their calls failed
//! (T-0099).
//!
//! `listing/` stays empty: the host runs agents in it to list their models
//! (T-0078), and creates it then.
//!
//! `session-folders/` of a profile holds a folder for each session without a
//! project, named after the session (D-0143). Agents write in them, so the host
//! reads nothing there. It creates each one when the agent of the session
//! starts, and never deletes one.

use std::fs;
use std::fs::DirBuilder;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

pub use self::error::StateError;
pub use self::lock::HostLock;
pub use self::lock::LOCK_FILE_NAME;
pub use self::logs::RotatingLog;
pub use self::migration::CURRENT_VERSION;
pub use self::migration::Migration;

mod backup;
mod error;
mod lock;
mod logs;
mod migration;
#[cfg(test)]
mod tests;
mod version;

/// Name of the only profile in the first milestone (D-0036).
pub const DEFAULT_PROFILE: &str = "Default";

/// The folder of a profile that holds the folders of its sessions without a
/// project.
const SESSION_FOLDERS: &str = "session-folders";

/// The mode of the state directory. The socket (D-0029), the logs and the
/// profiles are inside it, and no other user has a reason to open it.
pub const DIRECTORY_MODE: u32 = 0o700;

/// How many copies made before a migration the host keeps (D-0046).
pub const BACKUP_COUNT: usize = 3;

/// An open state directory at the version of this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDirectory {
	path: PathBuf,
}

impl StateDirectory {
	/// Opens the state directory at `path`, creating it when it is missing.
	///
	/// # Errors
	///
	/// Returns an error when the directory is newer than this host, when a
	/// migration fails, or when a file cannot be read or written.
	pub fn open(path: impl Into<PathBuf>) -> Result<Self, StateError> {
		return Self::open_with(path, CURRENT_VERSION, migration::MIGRATIONS);
	}

	/// Opens the directory for a host at `current_version` with its
	/// `migrations`. Each migration takes the directory one version forward,
	/// so `migrations` needs one for every version below `current_version`.
	///
	/// A directory of an older version is copied first, migrated step by step,
	/// and then its version file is written. A newer directory is left alone.
	///
	/// The directory is private to the user (mode 0700), whether it is new or
	/// already existed with a wider mode.
	///
	/// # Errors
	///
	/// Same as [`StateDirectory::open`].
	pub fn open_with(
		path: impl Into<PathBuf>,
		current_version: u32,
		migrations: &[Migration],
	) -> Result<Self, StateError> {
		let path = path.into();

		match version::read(&path)? {
			None => {
				secure(&path)?;
				create_layout(&path)?;
				version::write(&path, current_version)?;
			}
			Some(found) if found > current_version => {
				return Err(StateError::NewerDirectory { path, found, supported: current_version });
			}
			Some(found) if found < current_version => {
				secure(&path)?;
				backup::create(&path, found)?;
				migration::run(&path, found, current_version, migrations)?;
				create_layout(&path)?;
				version::write(&path, current_version)?;
				backup::prune(&path, BACKUP_COUNT)?;
			}
			Some(_) => {
				secure(&path)?;
				create_layout(&path)?;
			}
		}

		return Ok(Self { path });
	}

	/// The path of the directory.
	#[must_use]
	pub fn path(&self) -> &Path {
		return &self.path;
	}

	/// The version recorded in the directory.
	///
	/// # Errors
	///
	/// Returns an error when the version file cannot be read or is invalid.
	pub fn version(&self) -> Result<u32, StateError> {
		return version::read(&self.path)?.ok_or_else(|| StateError::MissingVersion { path: self.path.clone() });
	}

	/// The folder of the logs.
	#[must_use]
	pub fn logs(&self) -> PathBuf {
		return self.path.join("logs");
	}

	/// The empty folder where the host runs agents to list their models, so
	/// that no project's settings change them (T-0078).
	#[must_use]
	pub fn listing(&self) -> PathBuf {
		return self.path.join("listing");
	}

	/// The folder of a profile.
	#[must_use]
	pub fn profile(&self, name: &str) -> PathBuf {
		return self.path.join("profiles").join(name);
	}

	/// The folder that holds the folders of the sessions of a profile that have
	/// no project (D-0143). It is in the folder of the profile, with the rest
	/// of what the profile keeps of its sessions (D-0036).
	///
	/// The path is absolute and has no symbolic link, as the folder of a
	/// project has. A session keeps the path of its folder, and the next host
	/// can start in another working directory.
	///
	/// # Errors
	///
	/// Returns an error when the folder of the profile cannot be resolved, as
	/// when it does not exist.
	pub fn session_folders(&self, profile: &str) -> Result<PathBuf, StateError> {
		let profile = self.profile(profile);
		let resolved = fs::canonicalize(&profile).map_err(|source| StateError::io(&profile, source))?;

		return Ok(resolved.join(SESSION_FOLDERS));
	}

	/// The copies made before migrations, oldest first.
	///
	/// # Errors
	///
	/// Returns an error when the folder cannot be read.
	pub fn backups(&self) -> Result<Vec<PathBuf>, StateError> {
		return backup::list(&self.path);
	}
}

/// Creates the directory with mode 0700, or tightens one that exists. The
/// socket is inside it, so no other user reaches the socket even before the
/// socket's own mode is set.
fn secure(path: &Path) -> Result<(), StateError> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).map_err(|source| StateError::io(parent, source))?;
	}

	match DirBuilder::new().mode(DIRECTORY_MODE).create(path) {
		Ok(()) => {}
		Err(source) if source.kind() == ErrorKind::AlreadyExists => {}
		Err(source) => return Err(StateError::io(path, source)),
	}

	return fs::set_permissions(path, fs::Permissions::from_mode(DIRECTORY_MODE))
		.map_err(|source| StateError::io(path, source));
}

fn create_layout(path: &Path) -> Result<(), StateError> {
	for directory in [path.join("logs"), path.join("profiles").join(DEFAULT_PROFILE)] {
		fs::create_dir_all(&directory).map_err(|source| StateError::io(&directory, source))?;
	}

	return Ok(());
}
