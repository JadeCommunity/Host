use super::database::SessionStore;
use super::error::StoreError;
use jade_protocol::ProjectIdentifier;
use jade_protocol::Timestamp;
use rusqlite::OptionalExtension;
use rusqlite::Row;
use rusqlite::params;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;

/// A project as the store keeps it (D-0045).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProject {
	pub identifier: ProjectIdentifier,
	pub name: String,

	/// The folder, as the host resolved it when the project was added.
	pub folder: PathBuf,

	pub created_at: Timestamp,

	/// The names of the icon and of the color that a person chose, if any.
	pub icon: Option<String>,
	pub color: Option<String>,
}

const COLUMNS: &str = "identifier, name, folder, created_at, icon, color";

/// The icon and the color that a person chose for a project (T-0208). A project
/// of before has neither.
pub(super) const MARKS_MIGRATION: &str = "
ALTER TABLE projects ADD COLUMN icon TEXT;
ALTER TABLE projects ADD COLUMN color TEXT;
";

impl SessionStore {
	/// Every project, oldest first.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn projects(&self) -> Result<Vec<StoredProject>, StoreError> {
		let connection = self.lock();

		let projects = connection
			.prepare_cached(&format!("SELECT {COLUMNS} FROM projects ORDER BY created_at, identifier"))?
			.query_map([], read_project)?
			.collect::<Result<_, _>>()?;

		drop(connection);

		return Ok(projects);
	}

	/// The folders in which a person works with agents: those of the projects and
	/// those of the sessions, each once.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn folders(&self) -> Result<Vec<PathBuf>, StoreError> {
		let connection = self.lock();

		let folders = connection
			.prepare_cached("SELECT folder FROM projects UNION SELECT folder FROM sessions")?
			.query_map([], |row| {
				let folder: Vec<u8> = row.get("folder")?;

				return Ok(PathBuf::from(OsStr::from_bytes(&folder)));
			})?
			.collect::<Result<_, _>>()?;

		drop(connection);

		return Ok(folders);
	}

	/// The project with this identifier.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn project(&self, identifier: &ProjectIdentifier) -> Result<Option<StoredProject>, StoreError> {
		let connection = self.lock();

		let project = connection
			.prepare_cached(&format!("SELECT {COLUMNS} FROM projects WHERE identifier = ?1"))?
			.query_row([identifier.as_str()], read_project)
			.optional()?;

		drop(connection);

		return Ok(project);
	}

	/// The project of a folder.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn project_in_folder(&self, folder: &Path) -> Result<Option<StoredProject>, StoreError> {
		let connection = self.lock();

		let project = connection
			.prepare_cached(&format!("SELECT {COLUMNS} FROM projects WHERE folder = ?1"))?
			.query_row([folder.as_os_str().as_bytes()], read_project)
			.optional()?;

		drop(connection);

		return Ok(project);
	}

	/// Adds a project.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written, as when a project has the
	/// identifier or the folder already.
	pub fn insert_project(&self, project: &StoredProject) -> Result<(), StoreError> {
		self.execute(
			"INSERT INTO projects (identifier, name, folder, created_at, icon, color) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
			params![
				project.identifier.as_str(),
				project.name,
				project.folder.as_os_str().as_bytes(),
				project.created_at.0,
				project.icon,
				project.color,
			],
		)?;

		return Ok(());
	}

	/// Gives a project another name. Returns whether a project has the
	/// identifier.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn rename_project(&self, identifier: &ProjectIdentifier, name: &str) -> Result<bool, StoreError> {
		let changed =
			self.execute("UPDATE projects SET name = ?2 WHERE identifier = ?1", params![identifier.as_str(), name])?;

		return Ok(changed > 0);
	}

	/// Replaces the icon and the color of a project. Returns whether a project
	/// has the identifier.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn set_project_mark(
		&self,
		identifier: &ProjectIdentifier,
		icon: Option<&str>,
		color: Option<&str>,
	) -> Result<bool, StoreError> {
		let changed = self.execute(
			"UPDATE projects SET icon = ?2, color = ?3 WHERE identifier = ?1",
			params![identifier.as_str(), icon, color],
		)?;

		return Ok(changed > 0);
	}

	/// Removes a project. Returns whether a project had the identifier. Its
	/// folder is not touched, and neither are its sessions: see
	/// [`delete_project_sessions`](Self::delete_project_sessions).
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn remove_project(&self, identifier: &ProjectIdentifier) -> Result<bool, StoreError> {
		let changed = self.execute("DELETE FROM projects WHERE identifier = ?1", [identifier.as_str()])?;

		return Ok(changed > 0);
	}

	/// Deletes the sessions of a project from the index and the cache, with
	/// their transcripts and logs, and returns how many. The histories that
	/// the agents keep are not touched.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn delete_project_sessions(&self, identifier: &ProjectIdentifier) -> Result<usize, StoreError> {
		// The foreign keys of the other tables delete the rest.
		return self.execute("DELETE FROM sessions WHERE project = ?1", [identifier.as_str()]);
	}
}

fn read_project(row: &Row<'_>) -> rusqlite::Result<StoredProject> {
	let identifier: String = row.get(0)?;
	let folder: Vec<u8> = row.get(2)?;

	return Ok(StoredProject {
		identifier: ProjectIdentifier::new(identifier),
		name: row.get(1)?,
		folder: PathBuf::from(OsStr::from_bytes(&folder)),
		created_at: Timestamp(row.get(3)?),
		icon: row.get(4)?,
		color: row.get(5)?,
	});
}
