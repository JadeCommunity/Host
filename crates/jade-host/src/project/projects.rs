use super::failure::ProjectFailure;
use crate::agent::ProjectFolders;
use crate::agent::identifier::now;
use crate::agent::identifier::random_identifier;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredProject;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::Project;
use jade_protocol::ProjectAddError;
use jade_protocol::ProjectAddParameters;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectListResult;
use jade_protocol::ProjectRemoveError;
use jade_protocol::ProjectRemoved;
use jade_protocol::ProjectRenameError;
use jade_protocol::ProjectsSnapshot;
use jade_protocol::Update;
use jade_protocol::method::MethodError;
use jade_protocol::method::reason::FolderNotFound;
use jade_protocol::method::reason::NameEmpty;
use jade_protocol::method::reason::ProjectNotFound;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

/// The projects of a profile (D-0045): folders that a person added, in the
/// profile's database, and the topic `projects` that tells clients when the
/// list changes (D-0083).
///
/// A subscription to the topic that gives no sequence number starts with a
/// snapshot of every project. The sequence numbers live in memory, so they
/// start again with the host (D-0081).
///
/// Whether a folder still exists is read when a project is listed. Nothing
/// watches the folders, so the topic does not announce a folder that went
/// missing.
pub struct Projects {
	store: Arc<SessionStore>,

	/// Held while a change is written and published, so the updates of the
	/// topic come in the order of the changes and a snapshot matches its
	/// sequence number.
	changes: Mutex<()>,

	topic: Topic,
}

impl Projects {
	/// The projects that `store` keeps.
	#[must_use]
	pub fn new(store: Arc<SessionStore>) -> Arc<Self> {
		return Arc::new_cyclic(|projects: &Weak<Self>| {
			let projects = projects.clone();

			// A snapshot that cannot be read from the database is no snapshot,
			// and the subscription that asked for it fails.
			let topic = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return projects.upgrade().and_then(|projects| return projects.snapshot().ok());
			});

			return Self { store, changes: Mutex::new(()), topic };
		});
	}

	/// The topic `projects`.
	#[must_use]
	pub const fn topic(&self) -> &Topic {
		return &self.topic;
	}

	/// The projects, oldest first, and the sequence number of the topic that
	/// they reflect.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn list(&self) -> Result<ProjectListResult, StoreError> {
		let changes = self.lock();

		let projects = self.store.projects()?.iter().map(to_project).collect();
		let sequence = self.topic.latest_sequence();
		drop(changes);

		return Ok(ProjectListResult { projects, sequence });
	}

	/// The project with this identifier.
	///
	/// # Errors
	///
	/// Fails when no project has the identifier, and when the database cannot
	/// be read.
	pub fn get<E>(&self, identifier: &ProjectIdentifier) -> Result<Project, ProjectFailure<E>>
	where
		E: MethodError + From<ProjectNotFound>,
	{
		let project = self.store.project(identifier)?;

		return project
			.as_ref()
			.map(to_project)
			.ok_or_else(|| return ProjectFailure::Rejected(ProjectNotFound { project: identifier.clone() }.into()));
	}

	/// Adds the folder as a project, named after the folder unless the
	/// parameters give a name. A folder that already is a project returns that
	/// project, as it is.
	///
	/// The host resolves the folder first, so another spelling of the same
	/// folder, through a symbolic link or with a `..`, is the same project.
	///
	/// # Errors
	///
	/// Fails when the name is empty, when the path is not an absolute path to
	/// a folder on the host, and when the database cannot be written.
	pub fn add(&self, parameters: &ProjectAddParameters) -> Result<Project, ProjectFailure<ProjectAddError>> {
		let name = parameters.name.as_deref().map(clean_name).transpose()?;
		let folder = resolve_folder(&parameters.folder)?;

		let changes = self.lock();

		if let Some(existing) = self.store.project_in_folder(&folder)? {
			return Ok(to_project(&existing));
		}

		let project = StoredProject {
			identifier: ProjectIdentifier::new(random_identifier()),
			name: name.unwrap_or_else(|| return folder_name(&folder)),
			folder,
			created_at: now(),
		};

		self.store.insert_project(&project)?;

		let project = to_project(&project);
		self.topic.publish(encode(&Update::Project(project.clone())));
		drop(changes);

		return Ok(project);
	}

	/// Gives a project another name.
	///
	/// # Errors
	///
	/// Fails when the name is empty, when no project has the identifier, and
	/// when the database cannot be written.
	pub fn rename(
		&self,
		identifier: &ProjectIdentifier,
		name: &str,
	) -> Result<Project, ProjectFailure<ProjectRenameError>> {
		let name = clean_name(name)?;

		let changes = self.lock();

		if !self.store.rename_project(identifier, &name)? {
			return Err(ProjectFailure::Rejected(ProjectNotFound { project: identifier.clone() }.into()));
		}

		let project = self.get::<ProjectRenameError>(identifier)?;
		self.topic.publish(encode(&Update::Project(project.clone())));
		drop(changes);

		return Ok(project);
	}

	/// Removes a project from the list. Its folder is not touched, and
	/// neither are the histories that agents keep. Its sessions are the
	/// caller's to remove first.
	///
	/// # Errors
	///
	/// Fails when no project has the identifier, and when the database cannot
	/// be written.
	pub fn remove(&self, identifier: &ProjectIdentifier) -> Result<(), ProjectFailure<ProjectRemoveError>> {
		let changes = self.lock();

		if !self.store.remove_project(identifier)? {
			return Err(ProjectFailure::Rejected(ProjectNotFound { project: identifier.clone() }.into()));
		}

		self.topic
			.publish(encode(&Update::ProjectRemoved(ProjectRemoved { project: identifier.clone() })));
		drop(changes);

		return Ok(());
	}

	fn snapshot(&self) -> Result<Snapshot, StoreError> {
		let changes = self.lock();

		let projects = self.store.projects()?.iter().map(to_project).collect();
		let sequence = self.topic.latest_sequence();
		drop(changes);

		return Ok(Snapshot { sequence, payload: encode(&Update::ProjectsSnapshot(ProjectsSnapshot { projects })) });
	}

	fn lock(&self) -> MutexGuard<'_, ()> {
		// The guard protects no data, only the order of writes and
		// publications.
		return self.changes.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

impl ProjectFolders for Projects {
	fn folder(&self, project: &ProjectIdentifier) -> Option<PathBuf> {
		return self.store.project(project).ok().flatten().map(|project| return project.folder);
	}
}

fn to_project(project: &StoredProject) -> Project {
	return Project {
		identifier: project.identifier.clone(),
		name: project.name.clone(),
		folder: project.folder.to_string_lossy().into_owned(),
		folder_exists: project.folder.is_dir(),
	};
}

/// The name without the white space around it.
fn clean_name<E>(name: &str) -> Result<String, ProjectFailure<E>>
where
	E: MethodError + From<NameEmpty>,
{
	let name = name.trim();

	if name.is_empty() {
		return Err(ProjectFailure::Rejected(NameEmpty {}.into()));
	}

	return Ok(name.to_owned());
}

/// The folder as the host reaches it, with symbolic links followed.
fn resolve_folder<E>(folder: &str) -> Result<PathBuf, ProjectFailure<E>>
where
	E: MethodError + From<FolderNotFound>,
{
	let not_found = || return ProjectFailure::Rejected(FolderNotFound { folder: folder.to_owned() }.into());
	let path = Path::new(folder);

	if !path.is_absolute() {
		return Err(not_found());
	}

	let resolved = fs::canonicalize(path).map_err(|_| return not_found())?;

	if !resolved.is_dir() {
		return Err(not_found());
	}

	return Ok(resolved);
}

/// The name of a project that a person did not name: the last part of its
/// folder, or the whole path for the root.
fn folder_name(folder: &Path) -> String {
	return folder
		.file_name()
		.map_or_else(|| return folder.to_string_lossy(), |name| return name.to_string_lossy())
		.into_owned();
}

fn encode(update: &Update) -> Payload {
	// The updates hold strings, numbers and booleans, which serde_json always
	// encodes.
	return Payload::new(update).expect("an update of the projects encodes as JSON");
}
