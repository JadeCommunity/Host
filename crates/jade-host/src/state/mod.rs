//! The state directory (D-0046): a version number, the logs, and the
//! data of the person. A host refuses the directory of a newer one.
//!
//! ```text
//! <state directory>/
//!   version
//!   logs/
//!     events.log
//!     plugins.log
//!   profiles/
//!     Default/
//!       backups/
//!       session-folders/
//!       sessions.sqlite
//!   listing/
//! ```
//!
//! `events.log` has a line for each thing that the host decides about a session, without
//! any text of a conversation (D-0169).
//!
//! `plugins.log` holds what the plugins log, and why their calls failed
//! (T-0099).
//!
//! `listing/` stays empty: the host runs agents in it to list their models
//! (T-0078), and creates it then.
//!
//! `profiles/Default/` is the folder of the data (see [`StateDirectory::data`]).
//!
//! `session-folders/` holds a folder for each session without a
//! project, named after the session (D-0143). Agents write in them, so the host
//! reads nothing there. It creates each one when the agent of the session
//! starts, and never deletes one.
//!
//! `sessions.sqlite` has a version of its own. `backups/` holds the
//! copies that the host makes before it migrates it (T-0234).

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

mod error;
mod lock;
mod logs;
#[cfg(test)]
mod tests;
mod version;

/// The folder of the data, whose name is from the time when Jade was to have
/// profiles (T-0210).
///
/// It must not move. Agents find their own history by the folder that they run
/// in, and that of a session without a project is inside this one: after a move,
/// Pi goes on with an empty history and says nothing.
const DATA_FOLDER: &str = "profiles/Default";

/// The folder in that of the data that holds the folders of the sessions without
/// a project.
const SESSION_FOLDERS: &str = "session-folders";

/// The mode of the state directory. The socket (D-0029), the logs and the
/// data are inside it, and no other user has a reason to open it.
pub const DIRECTORY_MODE: u32 = 0o700;

/// The version of the state directory that this host writes. It is about where
/// things are, and the first one is the only one so far. The next one needs a
/// migration, which this host does not have.
pub const CURRENT_VERSION: u32 = 1;

/// An open state directory at the version of this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDirectory {
	path: PathBuf,
}

impl StateDirectory {
	/// Opens the state directory at `path`, creating it when it is missing. A
	/// newer directory is left alone.
	///
	/// The directory is private to the user (mode 0700), whether it is new or
	/// already existed with a wider mode.
	///
	/// # Errors
	///
	/// Returns an error when the directory is newer than this host, or when a file
	/// cannot be read or written.
	pub fn open(path: impl Into<PathBuf>) -> Result<Self, StateError> {
		let path = path.into();
		let found = version::read(&path)?;

		if let Some(found) = found.filter(|found| return *found > CURRENT_VERSION) {
			return Err(StateError::NewerDirectory { path, found, supported: CURRENT_VERSION });
		}

		secure(&path)?;
		create_layout(&path)?;

		if found.is_none() {
			version::write(&path, CURRENT_VERSION)?;
		}

		return Ok(Self { path });
	}

	/// The path of the directory.
	#[must_use]
	pub fn path(&self) -> &Path {
		return &self.path;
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

	/// The folder with the files that the agents of the default plugins read, one
	/// folder for each plugin (T-0200). The host writes them when it starts.
	#[must_use]
	pub fn agent_files(&self) -> PathBuf {
		return self.path.join("agent-files");
	}

	/// The folder with the sessions, the projects and the settings.
	#[must_use]
	pub fn data(&self) -> PathBuf {
		return self.path.join(DATA_FOLDER);
	}

	/// The folder that holds the folders of the sessions that have no
	/// project (D-0143).
	///
	/// The path is absolute and has no symbolic link, as the folder of a
	/// project has. A session keeps the path of its folder, and the next host
	/// can start in another working directory.
	///
	/// # Errors
	///
	/// Returns an error when the folder of the data cannot be resolved, as
	/// when it does not exist.
	pub fn session_folders(&self) -> Result<PathBuf, StateError> {
		let data = self.data();
		let resolved = fs::canonicalize(&data).map_err(|source| StateError::io(&data, source))?;

		return Ok(resolved.join(SESSION_FOLDERS));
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
	for directory in [path.join("logs"), path.join(DATA_FOLDER)] {
		fs::create_dir_all(&directory).map_err(|source| StateError::io(&directory, source))?;
	}

	return Ok(());
}
