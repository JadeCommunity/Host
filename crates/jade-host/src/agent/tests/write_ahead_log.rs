//! The database as a crash after any of its writes would leave it.

use crate::session_store::DATABASE_FILE_NAME;
use std::fs;
use std::path::Path;

/// The length of the header of a write-ahead log, and of the header of each of
/// its frames (<https://sqlite.org/fileformat2.html#walformat>).
const LOG_HEADER: usize = 32;
const FRAME_HEADER: usize = 24;

fn number_at(bytes: &[u8], position: usize) -> u32 {
	return u32::from_be_bytes(bytes[position..position + 4].try_into().expect("four bytes"));
}

/// Where each transaction ends in a write-ahead log. A frame that ends one has
/// the size of the database in its header.
fn ends_of_transactions(log: &[u8]) -> Vec<usize> {
	let page = usize::try_from(number_at(log, 8)).expect("the size of a page");
	let frame = FRAME_HEADER + page;

	return (LOG_HEADER..log.len())
		.step_by(frame)
		.filter(|start| return number_at(log, start + 4) != 0)
		.map(|start| return start + frame)
		.collect();
}

/// Calls `look` for each write that the session database at `database` had, in
/// their order, with a folder that has the database as it was after that write.
/// Returns how many there were.
pub fn after_each_write(database: &Path, mut look: impl FnMut(&Path)) -> usize {
	let log = fs::read(database.with_extension("sqlite-wal")).expect("the write-ahead log reads");
	let ends = ends_of_transactions(&log);

	for end in &ends {
		let folder = tempfile::tempdir().expect("a temporary folder");
		let copy = folder.path().join(DATABASE_FILE_NAME);

		fs::copy(database, &copy).expect("the database is copied");
		fs::write(copy.with_extension("sqlite-wal"), &log[..*end]).expect("the log is copied");

		look(folder.path());
	}

	return ends.len();
}
