use crate::session_store::SessionStore;
use crate::session_store::StoredProject;
use jade_protocol::ProjectIdentifier;
use jade_protocol::Timestamp;
use std::path::PathBuf;

fn project(identifier: &str, folder: &str) -> StoredProject {
	return StoredProject {
		identifier: ProjectIdentifier::new(identifier),
		name: identifier.to_owned(),
		folder: PathBuf::from(folder),
		created_at: Timestamp(1),
	};
}

#[test]
fn a_database_from_before_the_projects_gets_their_table() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	drop(SessionStore::open(&path).expect("the store opens"));

	// Make the file what a host of T-0056 left: the sessions with line counts, at version 2.
	let connection = rusqlite::Connection::open(&path).expect("the file opens");
	connection
		.execute_batch(
			"DROP TABLE projects; DROP TABLE requests; DROP TABLE settings; DROP TABLE images; DROP TABLE queued_prompts;",
		)
		.expect("the tables are dropped");

	connection.pragma_update(None, "user_version", 2).expect("the version is set");
	drop(connection);

	let store = SessionStore::open(&path).expect("the store migrates");
	store.insert_project(&project("a", "/a")).expect("the project is added");

	assert_eq!(store.projects().expect("the projects read").len(), 1);

	let connection = rusqlite::Connection::open(&path).expect("the file opens");
	let version: i64 = connection
		.pragma_query_value(None, "user_version", |row| return row.get(0))
		.expect("the version reads");

	assert_eq!(version, 8);
}

#[test]
fn a_folder_belongs_to_one_project() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let store = SessionStore::open(&directory.path().join("sessions.sqlite")).expect("the store opens");

	store.insert_project(&project("a", "/a")).expect("the project is added");

	assert!(store.insert_project(&project("b", "/a")).is_err());
	assert_eq!(store.project_in_folder(std::path::Path::new("/a")).expect("it reads"), Some(project("a", "/a")));
}
