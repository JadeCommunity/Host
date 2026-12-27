use crate::agent::identifier::now;
use crate::agent::identifier::random_identifier;
use crate::session_store::RequestFailure;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredProject;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::PROJECT_COMMAND_LIMIT;
use jade_protocol::Project;
use jade_protocol::ProjectAddError;
use jade_protocol::ProjectAddParameters;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectListResult;
use jade_protocol::ProjectRemoveError;
use jade_protocol::ProjectRemoved;
use jade_protocol::ProjectRenameError;
use jade_protocol::ProjectSetMarkError;
use jade_protocol::ProjectSetMarkParameters;
use jade_protocol::ProjectSetWorktreesError;
use jade_protocol::ProjectSetWorktreesParameters;
use jade_protocol::ProjectWorktrees;
use jade_protocol::ProjectsSnapshot;
use jade_protocol::Update;
use jade_protocol::is_mark_name;
use jade_protocol::method::MethodError;
use jade_protocol::method::reason::CommandInvalid;
use jade_protocol::method::reason::FolderNotFound;
use jade_protocol::method::reason::MarkNameInvalid;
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

/// The projects (D-0045): folders that a person added, in the
/// session database, and the topic `projects` that tells clients when the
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

			let topic = Topic::with_stored_snapshots(DEFAULT_RETENTION, 0, move || {
				return projects.upgrade().map(|projects| return projects.snapshot());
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
	pub fn get<E>(&self, identifier: &ProjectIdentifier) -> Result<Project, RequestFailure<E>>
	where
		E: MethodError + From<ProjectNotFound>,
	{
		let project = self.store.project(identifier)?;

		return project
			.as_ref()
			.map(to_project)
			.ok_or_else(|| return RequestFailure::rejected(ProjectNotFound { project: identifier.clone() }));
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
	pub fn add(&self, parameters: &ProjectAddParameters) -> Result<Project, RequestFailure<ProjectAddError>> {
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
			icon: None,
			color: None,
			worktrees: ProjectWorktrees::default(),
		};

		self.store.insert_project(&project)?;

		let project = to_project(&project);
		self.topic.publish(&Update::Project(project.clone()));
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
	) -> Result<Project, RequestFailure<ProjectRenameError>> {
		let name = clean_name(name)?;

		let changes = self.lock();

		if !self.store.rename_project(identifier, &name)? {
			return Err(RequestFailure::rejected(ProjectNotFound { project: identifier.clone() }));
		}

		let project = self.get::<ProjectRenameError>(identifier)?;
		self.topic.publish(&Update::Project(project.clone()));
		drop(changes);

		return Ok(project);
	}

	/// Chooses the icon and the color of a project. What the parameters leave
	/// out stays, and `null` takes a choice back. A name that no client knows is
	/// kept as it is, because the clients decide which icons and colors there are.
	///
	/// # Errors
	///
	/// Fails when a name is not written as one, when no project has the
	/// identifier, and when the database cannot be written.
	pub fn set_mark(
		&self,
		parameters: &ProjectSetMarkParameters,
	) -> Result<Project, RequestFailure<ProjectSetMarkError>> {
		let ProjectSetMarkParameters { project: identifier, icon, color } = parameters;
		let mut names = [icon, color].into_iter().flatten().flatten();

		if !names.all(|name| return is_mark_name(name)) {
			return Err(RequestFailure::rejected(MarkNameInvalid {}));
		}

		let changes = self.lock();
		let mut project = self.get::<ProjectSetMarkError>(identifier)?;

		if let Some(icon) = icon {
			project.icon.clone_from(icon);
		}

		if let Some(color) = color {
			project.color.clone_from(color);
		}

		if !self
			.store
			.set_project_mark(identifier, project.icon.as_deref(), project.color.as_deref())?
		{
			return Err(RequestFailure::rejected(ProjectNotFound { project: identifier.clone() }));
		}

		self.topic.publish(&Update::Project(project.clone()));
		drop(changes);

		return Ok(project);
	}

	/// Chooses how the sessions of a project get their worktrees. What the parameters
	/// leave out stays, and `null` or only white space takes a command back.
	///
	/// # Errors
	///
	/// Fails when a command is one that no shell can get, when no project has the
	/// identifier, and when the database cannot be written.
	pub fn set_worktrees(
		&self,
		parameters: &ProjectSetWorktreesParameters,
	) -> Result<Project, RequestFailure<ProjectSetWorktreesError>> {
		let ProjectSetWorktreesParameters { project: identifier, new_worktree, create_command, remove_command } =
			parameters;

		let [create_command, remove_command] = [create_command, remove_command].map(|command| {
			return command
				.as_ref()
				.map(|command| return clean_command(command.as_deref()))
				.transpose();
		});
		let (create_command, remove_command) = (create_command?, remove_command?);

		let changes = self.lock();
		let mut project = self.get::<ProjectSetWorktreesError>(identifier)?;

		if let Some(new_worktree) = new_worktree {
			project.worktrees.new_worktree = *new_worktree;
		}

		if let Some(command) = create_command {
			project.worktrees.create_command = command;
		}

		if let Some(command) = remove_command {
			project.worktrees.remove_command = command;
		}

		if !self.store.set_project_worktrees(identifier, &project.worktrees)? {
			return Err(RequestFailure::rejected(ProjectNotFound { project: identifier.clone() }));
		}

		self.topic.publish(&Update::Project(project.clone()));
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
	pub fn remove(&self, identifier: &ProjectIdentifier) -> Result<(), RequestFailure<ProjectRemoveError>> {
		let changes = self.lock();

		if !self.store.remove_project(identifier)? {
			return Err(RequestFailure::rejected(ProjectNotFound { project: identifier.clone() }));
		}

		self.topic
			.publish(&Update::ProjectRemoved(ProjectRemoved { project: identifier.clone() }));
		drop(changes);

		return Ok(());
	}

	fn snapshot(&self) -> Result<Snapshot, StoreError> {
		let ProjectListResult { projects, sequence } = self.list()?;
		let payload = Payload::from(&Update::ProjectsSnapshot(ProjectsSnapshot { projects }));

		return Ok(Snapshot { sequence, payload });
	}

	fn lock(&self) -> MutexGuard<'_, ()> {
		// The guard protects no data, only the order of writes and
		// publications.
		return self.changes.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

fn to_project(project: &StoredProject) -> Project {
	return Project {
		identifier: project.identifier.clone(),
		name: project.name.clone(),
		folder: project.folder.to_string_lossy().into_owned(),
		folder_exists: project.folder.is_dir(),
		icon: project.icon.clone(),
		color: project.color.clone(),
		worktrees: project.worktrees.clone(),
	};
}

/// The name without the white space around it.
fn clean_name<E>(name: &str) -> Result<String, RequestFailure<E>>
where
	E: MethodError + From<NameEmpty>,
{
	let name = name.trim();

	if name.is_empty() {
		return Err(RequestFailure::rejected(NameEmpty {}));
	}

	return Ok(name.to_owned());
}

/// The command as the person wrote it, or none when it has only white space.
fn clean_command(command: Option<&str>) -> Result<Option<String>, RequestFailure<ProjectSetWorktreesError>> {
	let Some(command) = command.filter(|command| return !command.trim().is_empty()) else {
		return Ok(None);
	};

	if command.len() > PROJECT_COMMAND_LIMIT || command.contains('\0') {
		return Err(RequestFailure::rejected(CommandInvalid {}));
	}

	return Ok(Some(command.to_owned()));
}

/// The folder as the host reaches it, with symbolic links followed.
fn resolve_folder<E>(folder: &str) -> Result<PathBuf, RequestFailure<E>>
where
	E: MethodError + From<FolderNotFound>,
{
	let not_found = || return RequestFailure::rejected(FolderNotFound { folder: folder.to_owned() });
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
