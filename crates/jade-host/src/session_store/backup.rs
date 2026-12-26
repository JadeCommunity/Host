//! The copies of a database that the host makes before it changes its tables
//! (D-0046). They are the way back to an older host, which refuses the database
//! after the change.
//!
//! They are in the folder `backups` beside the database, as
//! `<sequence>-version-<version>.sqlite`. SQLite makes them, so each one has the
//! writes that only the journal of the database holds.

use rusqlite::Connection;
use rusqlite::MAIN_DB;
use rusqlite::backup::NO_PROGRESS;
use std::fs;
use std::fs::File;
use std::io;
use std::io::ErrorKind;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

/// How many copies the host keeps.
const KEPT_COPIES: usize = 3;

/// The name of a copy that is not whole yet, and that of its journal. A host that
/// was killed leaves them behind.
const UNFINISHED: [&str; 2] = ["unfinished.sqlite", "unfinished.sqlite-journal"];

const EXTENSION: &str = ".sqlite";
const VERSION_MARK: &str = "-version-";

/// A copy that is whole.
struct WholeCopy {
	/// Its place among the copies. The newest has the highest.
	sequence: u64,

	/// The version of the database in it.
	version: i64,

	path: PathBuf,
}

/// Copies `database`, which `connection` has open at `version`, and returns the
/// path of the copy.
///
/// The copy gets its name once it is whole and on the disk. An older one of the
/// same version goes then: a start that fails again and again must not take the
/// place of the copies of other versions.
pub(super) fn create(connection: &Connection, database: &Path, version: i64) -> io::Result<PathBuf> {
	let folder = folder_of(database);

	fs::create_dir_all(&folder)?;
	remove_unfinished(&folder)?;

	let older = list(&folder)?;
	let sequence = older.last().map_or(1, |last| return last.sequence + 1);
	let path = folder.join(format!("{sequence:06}{VERSION_MARK}{version}{EXTENSION}"));

	// The start waits for the copy, which can be large. The host has no other place
	// for a word about it before it serves.
	let _ =
		writeln!(io::stderr().lock(), "jade: copying the session database to {} before changing it", path.display());

	if let Err(error) = copy(connection, &folder, &path) {
		// A part of a copy is of no use, and takes room on a disk that may have none.
		let _ = remove_unfinished(&folder);

		return Err(error);
	}

	let (same_version, others): (Vec<_>, Vec<_>) = older.into_iter().partition(|copy| return copy.version == version);
	let excess = (others.len() + 1).saturating_sub(KEPT_COPIES);

	for copy in same_version.iter().chain(&others[..excess]) {
		// One too many harms nothing, and the next copy removes it.
		let _ = fs::remove_file(&copy.path);
	}

	return Ok(path);
}

/// The newest copy of `database` that a host can open that knows versions up to
/// `supported`.
pub(super) fn find(database: &Path, supported: i64) -> Option<PathBuf> {
	return list(&folder_of(database))
		.ok()?
		.into_iter()
		.rfind(|copy| return copy.version <= supported)
		.map(|copy| return copy.path);
}

fn copy(connection: &Connection, folder: &Path, path: &Path) -> io::Result<()> {
	let unfinished = folder.join(UNFINISHED[0]);

	connection.backup(MAIN_DB, &unfinished, NO_PROGRESS).map_err(io::Error::other)?;

	fs::rename(&unfinished, path)?;

	return File::open(folder)?.sync_all();
}

fn folder_of(database: &Path) -> PathBuf {
	return database.with_file_name("backups");
}

/// The copies in `folder` that are whole, oldest first.
fn list(folder: &Path) -> io::Result<Vec<WholeCopy>> {
	let mut copies = Vec::new();

	for entry in fs::read_dir(folder)? {
		copies.extend(read_name(entry?.path()));
	}

	copies.sort_unstable_by_key(|copy| return copy.sequence);

	return Ok(copies);
}

/// The copy at `path`, or nothing when the name is that of another file.
fn read_name(path: PathBuf) -> Option<WholeCopy> {
	let name = path.file_name()?.to_str()?.strip_suffix(EXTENSION)?;
	let (sequence, version) = name.split_once(VERSION_MARK)?;
	let (sequence, version) = (sequence.parse().ok()?, version.parse().ok()?);

	return Some(WholeCopy { sequence, version, path });
}

/// Removes a copy that is not whole. Its journal goes too, because SQLite would
/// apply it to the next one.
fn remove_unfinished(folder: &Path) -> io::Result<()> {
	for name in UNFINISHED {
		match fs::remove_file(folder.join(name)) {
			Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
			_ => {}
		}
	}

	return Ok(());
}
