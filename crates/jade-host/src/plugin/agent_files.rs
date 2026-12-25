//! The files of a plugin that the program of its agent reads, such as an
//! extension that the agent loads (T-0200).

use super::error::LoadError;
use super::manifest::Manifest;
use super::source::PluginFiles;
use crate::state::DIRECTORY_MODE;
use std::fs;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::path::PathBuf;

/// What stands for the folder with the files in the arguments of an agent.
pub(super) const FILES_FOLDER: &str = "{files}";

/// Puts the files that the agents of `manifest` name where their programs can read
/// them, and the path of that folder into the arguments of the agents.
///
/// A plugin in a folder has them there. Those of a default plugin are in the
/// binary, so the host writes them into a folder of the plugin in `written`. Every
/// start of the host writes those that differ, as after an update.
///
/// # Errors
///
/// Fails when a file is not in the plugin, and when it cannot be written.
pub(super) fn place(files: &PluginFiles<'_>, manifest: &mut Manifest, written: Option<&Path>) -> Result<(), LoadError> {
	let identifier = manifest.identifier.clone();

	for agent in &mut manifest.agents {
		if agent.files.is_empty() {
			continue;
		}

		let folder = match (files, written) {
			(PluginFiles::Folder(folder), _) => folder.to_path_buf(),
			(PluginFiles::Embedded(_), Some(written)) => written.join(&identifier),
			(PluginFiles::Embedded(_), None) => return Err(LoadError::NoFolderForAgentFiles),
		};

		for file in &agent.files {
			let contents = files
				.read(file)
				.map_err(|source| return LoadError::AgentFile { path: files.describe(file), source })?;

			if matches!(files, PluginFiles::Embedded(_)) {
				write(&folder.join(file), &contents)?;
			}
		}

		for argument in &mut agent.arguments {
			*argument = argument.replace(FILES_FOLDER, &folder.display().to_string());
		}
	}

	return Ok(());
}

/// Writes `contents` to `path` when the file does not have them.
fn write(path: &Path, contents: &[u8]) -> Result<(), LoadError> {
	let failed = |source: io::Error| return LoadError::AgentFile { path: PathBuf::from(path), source };

	if fs::read(path).is_ok_and(|written| return written == contents) {
		return Ok(());
	}

	if let Some(folder) = path.parent() {
		DirBuilder::new()
			.recursive(true)
			.mode(DIRECTORY_MODE)
			.create(folder)
			.map_err(failed)?;
	}

	return fs::write(path, contents).map_err(failed);
}
