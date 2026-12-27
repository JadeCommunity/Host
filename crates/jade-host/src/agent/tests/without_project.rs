//! Sessions without a project, each in a folder of its own (D-0143).

use super::script::done;
use super::script::ends_turn;
use super::script::error_of;
use super::support::Client;
use super::support::Fixture;
use crate::state::DIRECTORY_MODE;
use jade_protocol::ProjectListResult;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

/// The file that the agent writes in the folder where it runs, at each
/// prompt, with its process identifier in it.
const FILE: &str = "note.txt";

/// An agent that writes [`FILE`] at each prompt.
fn writing_script() -> Value {
	return json!({ "prompt": [{ "processFile": FILE }, done("turnEnded")] });
}

fn folder_of(fixture: &Fixture, session: &SessionIdentifier) -> PathBuf {
	return fixture.session_folders().join(session.as_str());
}

fn names_in(folder: &Path) -> Vec<String> {
	return fs::read_dir(folder)
		.expect("the folder of the session exists")
		.map(|entry| return entry.expect("the folder reads").file_name().to_string_lossy().into_owned())
		.collect();
}

/// Sends a prompt and waits until its turn ends.
async fn run_a_turn(client: &mut Client, session: &SessionIdentifier) {
	client.prompt(session, "Write it down").await.expect("the prompt is sent");
	client.updates_until(ends_turn).await;
}

async fn remove_every_project(client: &mut Client) {
	let listed: ProjectListResult = client.call_ok("project/list", &json!({})).await;

	for project in listed.projects {
		let _: Value = client
			.call_ok("project/remove", &json!({ "project": project.identifier }))
			.await;
	}
}

#[tokio::test]
async fn a_session_without_a_project_runs_in_a_new_empty_folder() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	remove_every_project(&mut client).await;

	let created: Value = client.call_ok("session/create", &json!({ "agent": "scripted" })).await;
	let session: Session = serde_json::from_value(created.clone()).expect("the session decodes");
	let folder = folder_of(&fixture, &session.identifier);
	let before = names_in(&folder);

	client.subscribe(&session.identifier).await;
	run_a_turn(&mut client, &session.identifier).await;

	let listed: SessionListResult = client.call_ok("session/list", &json!({})).await;
	let mode = fs::metadata(&folder).expect("the folder exists").permissions().mode() & 0o777;

	assert_eq!(created.get("project"), None, "the project is absent, and not null");
	assert_eq!(before, Vec::<String>::new());
	assert_eq!(names_in(&folder), [FILE]);
	assert_eq!(mode, DIRECTORY_MODE);
	assert_eq!(listed.sessions.len(), 1);
	assert_eq!(listed.sessions[0].project, None);
}

#[tokio::test]
async fn two_sessions_without_a_project_do_not_share_their_files() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	let first = client.create_without_project().await;
	run_a_turn(&mut client, &first.identifier).await;

	let mut client = fixture.client().await;
	let second = client.create_without_project().await;
	run_a_turn(&mut client, &second.identifier).await;

	let read = |session: &Session| {
		return fs::read_to_string(folder_of(&fixture, &session.identifier).join(FILE)).expect("the agent wrote it");
	};

	assert_ne!(read(&first), read(&second), "each agent wrote a file of its own");
}

#[tokio::test]
async fn a_session_without_a_project_goes_on_in_its_folder_after_a_restart() {
	let mut fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	let session = client.create_without_project().await;
	run_a_turn(&mut client, &session.identifier).await;

	let folder = folder_of(&fixture, &session.identifier);
	let first = fs::read_to_string(folder.join(FILE)).expect("the agent wrote it");
	fs::write(folder.join("kept.txt"), "kept").expect("the file is written");

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let topic = format!("session/{}", session.identifier);

	client.subscribe_from(&topic, None).await;
	client.next_update().await;
	run_a_turn(&mut client, &session.identifier).await;

	let second = fs::read_to_string(folder.join(FILE)).expect("the agent wrote it");
	let opened: Session = client.call_ok("session/open", &json!({ "session": session.identifier })).await;

	assert_ne!(first, second, "another agent writes in the same folder");
	assert_eq!(fs::read_to_string(folder.join("kept.txt")).expect("the file stays"), "kept");
	assert_eq!(names_in(&fixture.session_folders()), [session.identifier.as_str()]);
	assert_eq!(opened.project, None);
}

#[tokio::test]
async fn a_prompt_creates_the_folder_of_a_session_without_a_project_again_when_it_is_gone() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	let session = client.create_without_project().await;
	let folder = folder_of(&fixture, &session.identifier);

	let _: Value = client.call_ok("session/close", &json!({ "session": session.identifier })).await;

	fs::remove_dir_all(&folder).expect("the folder is deleted");

	run_a_turn(&mut client, &session.identifier).await;

	assert_eq!(names_in(&folder), [FILE]);
}

#[tokio::test]
async fn a_session_whose_folder_cannot_be_created_shows_why_and_starts_later() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;

	// A file takes the place of the folder that holds the folders.
	fs::write(fixture.session_folders(), "").expect("the file is written");

	let session = client.create_without_project().await;
	let updates = client.updates_until(|update| return error_of(update).is_some()).await;
	let shown = updates.last().and_then(error_of).expect("the session shows an error");
	let refused = client.prompt(&session.identifier, "Hello").await.expect_err("no agent runs");

	fs::remove_file(fixture.session_folders()).expect("the file is deleted");
	run_a_turn(&mut client, &session.identifier).await;

	assert!(shown.message.contains("could not be created"), "{}", shown.message);
	assert_eq!(refused.code, error_code::SESSION_NOT_OPEN);
	assert_eq!(names_in(&folder_of(&fixture, &session.identifier)), [FILE]);
}

#[tokio::test]
async fn removing_projects_keeps_a_session_without_a_project_and_its_folder() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	let removed = client.create("first").await;
	let kept = client.create_without_project().await;

	remove_every_project(&mut client).await;

	let listed: SessionListResult = client.call_ok("session/list", &json!({})).await;
	let identifiers: Vec<_> = listed.sessions.iter().map(|session| return &session.identifier).collect();

	assert_eq!(identifiers, [&kept.identifier]);
	assert!(!fixture.sessions.has_agent(&removed.identifier));
	assert!(fixture.sessions.has_agent(&kept.identifier), "its agent goes on");
	assert!(folder_of(&fixture, &kept.identifier).is_dir());
}

#[tokio::test]
async fn settling_and_deleting_a_session_without_a_project_keep_its_folder() {
	let fixture = Fixture::new(&writing_script());
	let mut client = fixture.client().await;
	let session = client.create_without_project().await;
	run_a_turn(&mut client, &session.identifier).await;

	let parameters = json!({ "session": session.identifier });
	let _: Value = client.call_ok("session/settle", &parameters).await;
	client.delete(&session.identifier).await.expect("the session is deleted");

	assert_eq!(names_in(&folder_of(&fixture, &session.identifier)), [FILE]);
}
