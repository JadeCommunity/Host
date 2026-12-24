use crate::Error;
use std::fs;
use std::fs::File;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use tar::Archive;

/// Unpacks `archive` into `folder`, which then holds nothing else, and returns the paths of its files in the folder.
///
/// # Errors
///
/// Fails when the file is no archive, and when the folder cannot be written.
pub fn unpack(archive: &Path, folder: &Path) -> Result<Vec<PathBuf>, Error> {
	let unreadable = |source: io::Error| return Error::io("unpack", archive, source);

	if folder.exists() {
		fs::remove_dir_all(folder).map_err(|source| return Error::io("remove", folder, source))?;
	}

	fs::create_dir_all(folder).map_err(|source| return Error::io("create", folder, source))?;

	let file = File::open(archive).map_err(|source| return Error::io("read", archive, source))?;
	let mut files = Vec::new();

	for entry in Archive::new(file).entries().map_err(unreadable)? {
		let mut entry = entry.map_err(unreadable)?;
		let path = entry.path().map_err(unreadable)?.into_owned();

		// It writes nothing outside of the folder, whatever the path says.
		if entry.unpack_in(folder).map_err(unreadable)? && entry.header().entry_type().is_file() {
			files.push(path);
		}
	}

	return Ok(files);
}
