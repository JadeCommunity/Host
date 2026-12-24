use super::SESSION_FOLDERS;
use super::StateError;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;

const FOLDER: &str = "backups";

/// Copies the databases before a migration into
/// `backups/<sequence>-version-<from>/`, keeping their relative paths.
///
/// No database exists yet (T-0011). Files with the extension `.sqlite` stand
/// in for them, and the `version` file is copied with them.
///
/// The folders of the sessions without a project are left out. What is in them
/// belongs to the agents, also when its name looks like a database.
pub(super) fn create(directory: &Path, from: u32) -> Result<PathBuf, StateError> {
	let sequence = list(directory)?
		.last()
		.and_then(|path| sequence_of(path))
		.map_or(1, |last| last + 1);

	let target = directory.join(FOLDER).join(format!("{sequence:06}-version-{from}"));

	fs::create_dir_all(&target).map_err(|source| StateError::io(&target, source))?;
	copy_databases(directory, directory, &target)?;

	return Ok(target);
}

/// Lists the copies, oldest first.
pub(super) fn list(directory: &Path) -> Result<Vec<PathBuf>, StateError> {
	let folder = directory.join(FOLDER);
	let entries = match fs::read_dir(&folder) {
		Ok(entries) => entries,
		Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
		Err(source) => return Err(StateError::io(&folder, source)),
	};

	let mut paths = Vec::new();

	for entry in entries {
		let entry = entry.map_err(|source| StateError::io(&folder, source))?;

		if sequence_of(&entry.path()).is_some() {
			paths.push(entry.path());
		}
	}

	paths.sort();

	return Ok(paths);
}

/// Removes the oldest copies beyond `keep`.
pub(super) fn prune(directory: &Path, keep: usize) -> Result<(), StateError> {
	let copies = list(directory)?;
	let excess = copies.len().saturating_sub(keep);

	for copy in &copies[..excess] {
		fs::remove_dir_all(copy).map_err(|source| StateError::io(copy, source))?;
	}

	return Ok(());
}

fn sequence_of(path: &Path) -> Option<u64> {
	return path.file_name()?.to_str()?.split('-').next()?.parse().ok();
}

fn is_database(path: &Path) -> bool {
	let is_version = path.file_name().is_some_and(|name| name == "version");
	let is_sqlite = path.extension().is_some_and(|extension| extension == "sqlite");

	return is_version || is_sqlite;
}

fn copy_databases(root: &Path, current: &Path, target: &Path) -> Result<(), StateError> {
	let entries = fs::read_dir(current).map_err(|source| StateError::io(current, source))?;

	for entry in entries {
		let entry = entry.map_err(|source| StateError::io(current, source))?;
		let path = entry.path();
		let file_type = entry.file_type().map_err(|source| StateError::io(&path, source))?;

		if file_type.is_dir() {
			let skipped = path
				.file_name()
				.is_some_and(|name| return name == FOLDER || name == "logs" || name == SESSION_FOLDERS);

			if !skipped {
				copy_databases(root, &path, target)?;
			}

			continue;
		}

		if !is_database(&path) {
			continue;
		}

		let destination = target.join(path.strip_prefix(root).unwrap_or(&path));

		if let Some(parent) = destination.parent() {
			fs::create_dir_all(parent).map_err(|source| StateError::io(parent, source))?;
		}

		fs::copy(&path, &destination).map_err(|source| StateError::io(&path, source))?;
	}

	return Ok(());
}
