use crate::session_store::SessionStore;
use crate::session_store::StoredProject;
use crate::session_store::tests::support::create_older_database;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectWorktrees;
use jade_protocol::Timestamp;
use std::path::PathBuf;

fn project(identifier: &str, folder: &str) -> StoredProject {
	return StoredProject {
		identifier: ProjectIdentifier::new(identifier),
		name: identifier.to_owned(),
		folder: PathBuf::from(folder),
		created_at: Timestamp(1),
		icon: None,
		color: None,
		worktrees: ProjectWorktrees::default(),
	};
}

#[test]
fn a_database_from_before_the_projects_gets_their_table() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	// What a host of T-0056 left: the sessions with line counts.
	create_older_database(&path, 2);

	let store = SessionStore::open(&path).expect("the store migrates");
	store.insert_project(&project("a", "/a")).expect("the project is added");

	assert_eq!(store.projects().expect("the projects read").len(), 1);

	let connection = rusqlite::Connection::open(&path).expect("the file opens");
	let version: i64 = connection
		.pragma_query_value(None, "user_version", |row| return row.get(0))
		.expect("the version reads");

	assert_eq!(version, 16);
}

#[test]
fn a_project_from_before_the_marks_keeps_everything_and_has_none() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, 11);

	rusqlite::Connection::open(&path)
		.expect("the file opens")
		.execute(
			"INSERT INTO projects (identifier, name, folder, created_at) VALUES ('a', 'a', ?1, 1)",
			[b"/a".as_slice()],
		)
		.expect("the project of the older host is written");

	let store = SessionStore::open(&path).expect("the store migrates");

	assert_eq!(store.projects().expect("the projects read"), [project("a", "/a")]);
}

#[test]
fn a_project_from_before_the_worktrees_keeps_its_mark_and_works_in_its_folder() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, 15);

	rusqlite::Connection::open(&path)
		.expect("the file opens")
		.execute(
			"INSERT INTO projects (identifier, name, folder, created_at, icon) VALUES ('a', 'a', ?1, 1, 'bug')",
			[b"/a".as_slice()],
		)
		.expect("the project of the older host is written");

	let store = SessionStore::open(&path).expect("the store migrates");
	let expected = StoredProject { icon: Some("bug".to_owned()), ..project("a", "/a") };

	assert_eq!(store.projects().expect("the projects read"), [expected]);
}

#[test]
fn a_folder_belongs_to_one_project() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let store = SessionStore::open(&directory.path().join("sessions.sqlite")).expect("the store opens");

	store.insert_project(&project("a", "/a")).expect("the project is added");

	assert!(store.insert_project(&project("b", "/a")).is_err());
	assert_eq!(store.project_in_folder(std::path::Path::new("/a")).expect("it reads"), Some(project("a", "/a")));
}
