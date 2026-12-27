//! The scenarios of T-0024, over the socket with the scripted plugin.

use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::MARK_NAME_LIMIT;
use jade_protocol::PROJECT_COMMAND_LIMIT;
use jade_protocol::PROJECTS_TOPIC;
use jade_protocol::Project;
use jade_protocol::ProjectListResult;
use jade_protocol::ProjectWorktrees;
use jade_protocol::Session;
use jade_protocol::SessionListResult;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// A folder of the fixture's host that no project has yet.
fn new_folder(fixture: &Fixture, name: &str) -> PathBuf {
	let folder = fixture.folder(name);
	fs::create_dir_all(&folder).expect("the folder is made");

	return folder;
}

async fn add(client: &mut Client, folder: &Path) -> Project {
	return client.call_ok("project/add", &json!({ "folder": folder })).await;
}

async fn projects(client: &mut Client) -> Vec<Project> {
	let list: ProjectListResult = client.call_ok("project/list", &json!({})).await;

	return list.projects;
}

async fn sessions(client: &mut Client) -> Vec<Session> {
	let list: SessionListResult = client.call_ok("session/list", &json!({})).await;

	return list.sessions;
}

async fn create_session(client: &mut Client, project: &Project) -> Session {
	return client
		.call_ok("session/create", &json!({ "project": project.identifier, "agent": "scripted" }))
		.await;
}

#[tokio::test]
async fn adding_a_folder_lists_a_project_named_after_it() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");

	let project = add(&mut client, &folder).await;
	let listed = projects(&mut client).await;

	assert_eq!(project.name, "notes");
	assert_eq!(project.folder, folder.canonicalize().expect("the folder resolves").to_string_lossy());
	assert!(project.folder_exists);
	assert!(listed.contains(&project), "{listed:?}");
}

#[tokio::test]
async fn adding_a_folder_with_a_name_keeps_the_name() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");

	let project: Project = client
		.call_ok("project/add", &json!({ "folder": folder, "name": "  Field notes " }))
		.await;

	assert_eq!(project.name, "Field notes");
}

#[tokio::test]
async fn adding_the_same_folder_again_returns_the_existing_project() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");

	let first = add(&mut client, &folder).await;
	let again = add(&mut client, &folder).await;

	// Another spelling of the folder, and another name, change nothing.
	let spelled = folder.join("..").join("notes").join("");
	let other: Project = client
		.call_ok("project/add", &json!({ "folder": spelled, "name": "Another name" }))
		.await;

	assert_eq!(again, first);
	assert_eq!(other, first);

	let listed = projects(&mut client).await;
	assert_eq!(
		listed
			.iter()
			.filter(|project| return project.identifier == first.identifier)
			.count(),
		1
	);
}

#[tokio::test]
async fn a_path_that_is_not_a_folder_on_the_host_is_refused() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;

	let file = fixture.folder("file.txt");
	fs::write(&file, "text").expect("the file is written");

	for folder in [fixture.folder("missing"), file, PathBuf::from("relative/folder")] {
		let error = client
			.call("project/add", &json!({ "folder": folder }))
			.await
			.expect_err("the folder is refused");

		assert_eq!(error.code, error_code::FOLDER_NOT_FOUND, "{folder:?}");
	}

	let error = client
		.call("project/add", &json!({ "folder": fixture.folder("first"), "name": " " }))
		.await
		.expect_err("the name is refused");

	assert_eq!(error.code, error_code::NAME_EMPTY);
}

#[tokio::test]
async fn a_project_is_renamed_and_keeps_the_new_name_after_a_restart() {
	let mut fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;

	let renamed: Project = client
		.call_ok("project/rename", &json!({ "project": project.identifier, "name": " Journal " }))
		.await;

	let empty = client
		.call("project/rename", &json!({ "project": project.identifier, "name": "" }))
		.await
		.expect_err("an empty name is refused");

	let unknown = client
		.call("project/rename", &json!({ "project": "nothing", "name": "Name" }))
		.await
		.expect_err("an unknown project is refused");

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let listed = projects(&mut client).await;

	assert_eq!(renamed.name, "Journal");
	assert_eq!(empty.code, error_code::NAME_EMPTY);
	assert_eq!(unknown.code, error_code::PROJECT_NOT_FOUND);
	assert!(
		listed
			.iter()
			.any(|listed| return listed.identifier == project.identifier && listed.name == "Journal")
	);
}

#[tokio::test]
async fn a_project_keeps_the_icon_and_the_color_that_a_person_chose() {
	let mut fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;
	let set = |change: serde_json::Value| {
		let mut parameters = json!({ "project": project.identifier });

		for (name, value) in change.as_object().expect("a change is an object") {
			parameters[name] = value.clone();
		}

		return parameters;
	};

	assert_eq!((project.icon.as_deref(), project.color.as_deref()), (None, None));

	let both: Project = client
		.call_ok("project/set_mark", &set(json!({ "icon": "square-pen", "color": "violet" })))
		.await;

	assert_eq!((both.icon.as_deref(), both.color.as_deref()), (Some("square-pen"), Some("violet")));

	// What is left out stays, and `null` takes one choice back.
	let color: Project = client.call_ok("project/set_mark", &set(json!({ "color": "teal" }))).await;
	assert_eq!((color.icon.as_deref(), color.color.as_deref()), (Some("square-pen"), Some("teal")));

	let icon: Project = client.call_ok("project/set_mark", &set(json!({ "icon": null }))).await;
	assert_eq!((icon.icon.as_deref(), icon.color.as_deref()), (None, Some("teal")));

	let _: Project = client
		.call_ok("project/rename", &json!({ "project": project.identifier, "name": "Journal" }))
		.await;

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let listed = projects(&mut client).await;

	assert!(listed.contains(&Project { name: "Journal".to_owned(), ..icon }), "{listed:?}");
}

#[tokio::test]
async fn a_mark_that_is_not_written_as_a_name_changes_nothing() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;

	for name in ["", "Square Pen", "../pen", "é", &"a".repeat(MARK_NAME_LIMIT + 1)] {
		let error = client
			.call("project/set_mark", &json!({ "project": project.identifier, "icon": "bug", "color": name }))
			.await
			.expect_err("the name is refused");

		assert_eq!(error.code, error_code::MARK_NAME_INVALID, "{name:?}");
	}

	let unknown = client
		.call("project/set_mark", &json!({ "project": "nothing", "icon": "bug" }))
		.await
		.expect_err("an unknown project is refused");

	let longest: Project = client
		.call_ok("project/set_mark", &json!({ "project": project.identifier, "color": "a".repeat(MARK_NAME_LIMIT) }))
		.await;

	assert_eq!(unknown.code, error_code::PROJECT_NOT_FOUND);
	assert_eq!(longest.icon, None, "a refused request chose no icon");
	assert_eq!(longest.color.map(|color| return color.len()), Some(MARK_NAME_LIMIT));
}

#[tokio::test]
async fn a_project_keeps_how_its_sessions_get_their_worktrees() {
	let mut fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;
	let create = "git twig new -b \"$JADE_BRANCH\" \"$JADE_WORKTREE\"";

	assert_eq!(project.worktrees, ProjectWorktrees::default());

	let chosen: Project = client
		.call_ok(
			"project/set_worktrees",
			&json!({
				"project": project.identifier,
				"newWorktree": true,
				"createCommand": create,
				"removeCommand": "git twig remove \"$JADE_WORKTREE\"",
			}),
		)
		.await;

	assert!(chosen.worktrees.new_worktree);
	assert_eq!(chosen.worktrees.create_command.as_deref(), Some(create));

	// What is left out stays. `null` takes a command back, and so does an empty field.
	for nothing in [json!(null), json!(" \n")] {
		let _: Project = client
			.call_ok("project/set_worktrees", &json!({ "project": project.identifier, "removeCommand": "true" }))
			.await;

		let left: Project = client
			.call_ok("project/set_worktrees", &json!({ "project": project.identifier, "removeCommand": nothing }))
			.await;

		assert_eq!(left.worktrees, ProjectWorktrees { remove_command: None, ..chosen.worktrees.clone() });
	}

	let marked: Project = client
		.call_ok("project/set_mark", &json!({ "project": project.identifier, "icon": "bug" }))
		.await;

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let listed = projects(&mut client).await;

	assert_eq!(marked.worktrees.create_command.as_deref(), Some(create), "the mark changes nothing else");
	assert!(listed.contains(&marked), "{listed:?}");
}

#[tokio::test]
async fn a_command_that_no_shell_can_get_changes_nothing() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;

	for command in ["true\0", &"a".repeat(PROJECT_COMMAND_LIMIT + 1)] {
		for name in ["createCommand", "removeCommand"] {
			let mut parameters = json!({ "project": project.identifier, "newWorktree": true });
			parameters[name] = json!(command);

			let error = client
				.call("project/set_worktrees", &parameters)
				.await
				.expect_err("the command is refused");

			assert_eq!(error.code, error_code::COMMAND_INVALID);
		}
	}

	let unknown = client
		.call("project/set_worktrees", &json!({ "project": "nothing", "newWorktree": true }))
		.await
		.expect_err("an unknown project is refused");

	assert_eq!(unknown.code, error_code::PROJECT_NOT_FOUND);
	assert!(projects(&mut client).await.contains(&project), "a refused request chose nothing");
}

#[tokio::test]
async fn a_project_keeps_its_sessions_across_a_restart() {
	let mut fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let project = add(&mut client, &new_folder(&fixture, "notes")).await;

	let first = create_session(&mut client, &project).await;
	let second = create_session(&mut client, &project).await;

	assert_eq!(first.project.as_ref(), Some(&project.identifier));

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let listed = projects(&mut client).await;
	let mut identifiers: Vec<_> = sessions(&mut client)
		.await
		.into_iter()
		.filter(|session| return session.project.as_ref() == Some(&project.identifier))
		.map(|session| return session.identifier)
		.collect();

	identifiers.sort();

	let mut expected = vec![first.identifier, second.identifier];
	expected.sort();

	assert!(listed.contains(&project), "{listed:?}");
	assert_eq!(identifiers, expected);
}

#[tokio::test]
async fn removing_a_project_removes_its_sessions_and_keeps_its_folder() {
	let mut fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");
	fs::write(folder.join("keep.txt"), "kept").expect("the file is written");

	let project = add(&mut client, &folder).await;
	let other = add(&mut client, &new_folder(&fixture, "other")).await;
	let session = create_session(&mut client, &project).await;
	let kept = create_session(&mut client, &other).await;

	assert!(fixture.sessions.has_agent(&session.identifier), "creating a session starts its agent");

	let _: serde_json::Value = client
		.call_ok("project/remove", &json!({ "project": project.identifier }))
		.await;

	let listed = projects(&mut client).await;
	let remaining: Vec<_> = sessions(&mut client)
		.await
		.into_iter()
		.map(|session| return session.identifier)
		.collect();

	assert!(!listed.iter().any(|listed| return listed.identifier == project.identifier), "{listed:?}");
	assert!(listed.contains(&other), "{listed:?}");
	assert_eq!(remaining, vec![kept.identifier.clone()]);
	assert!(!fixture.sessions.has_agent(&session.identifier), "the agent of the removed session ended");
	assert_eq!(fs::read_to_string(folder.join("keep.txt")).expect("the folder is untouched"), "kept");

	let error = client
		.call("session/open", &json!({ "session": session.identifier }))
		.await
		.expect_err("the session is gone");

	assert_eq!(error.code, error_code::SESSION_NOT_FOUND);

	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let remaining: Vec<_> = sessions(&mut client)
		.await
		.into_iter()
		.map(|session| return session.identifier)
		.collect();

	assert_eq!(remaining, vec![kept.identifier], "the sessions stay removed after a restart");
}

#[tokio::test]
async fn removing_an_unknown_project_fails() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;

	let error = client
		.call("project/remove", &json!({ "project": "nothing" }))
		.await
		.expect_err("an unknown project is refused");

	assert_eq!(error.code, error_code::PROJECT_NOT_FOUND);
}

#[tokio::test]
async fn a_project_whose_folder_was_deleted_shows_it_and_starts_no_session() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");
	let project = add(&mut client, &folder).await;
	let session = create_session(&mut client, &project).await;

	let _: serde_json::Value = client.call_ok("session/close", &json!({ "session": session.identifier })).await;
	fs::remove_dir_all(&folder).expect("the folder is deleted");

	let listed = projects(&mut client).await;
	let missing = listed
		.iter()
		.find(|listed| return listed.identifier == project.identifier)
		.expect("the project stays in the list");

	let created = client
		.call("session/create", &json!({ "project": project.identifier, "agent": "scripted" }))
		.await
		.expect_err("no session starts in the project");

	let prompted = client
		.prompt(&session.identifier, "Hello")
		.await
		.expect_err("the session of the project does not start its agent either");

	assert!(!missing.folder_exists);
	assert_eq!(created.code, error_code::PROJECT_FOLDER_MISSING);
	assert_eq!(prompted.code, error_code::PROJECT_FOLDER_MISSING);
}

#[tokio::test]
async fn the_topic_starts_with_a_snapshot_and_tells_each_change() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = new_folder(&fixture, "notes");

	client.subscribe_from(PROJECTS_TOPIC, None).await;

	let Update::ProjectsSnapshot(snapshot) = client.next_update().await else {
		panic!("the topic starts with a snapshot");
	};

	let names: Vec<_> = snapshot.projects.iter().map(|project| return project.name.as_str()).collect();
	assert_eq!(names, ["first", "second"]);

	let project = add(&mut client, &folder).await;
	assert_eq!(client.next_update().await, Update::Project(project.clone()));

	// Adding the folder again changes nothing, so the next update is the rename.
	add(&mut client, &folder).await;

	let renamed: Project = client
		.call_ok("project/rename", &json!({ "project": project.identifier, "name": "Journal" }))
		.await;

	assert_eq!(client.next_update().await, Update::Project(renamed));

	let marked: Project = client
		.call_ok("project/set_mark", &json!({ "project": project.identifier, "icon": "bug" }))
		.await;

	assert_eq!(client.next_update().await, Update::Project(marked));

	let chosen: Project = client
		.call_ok("project/set_worktrees", &json!({ "project": project.identifier, "newWorktree": true }))
		.await;

	assert_eq!(client.next_update().await, Update::Project(chosen));

	let _: serde_json::Value = client
		.call_ok("project/remove", &json!({ "project": project.identifier }))
		.await;

	let Update::ProjectRemoved(removed) = client.next_update().await else {
		panic!("the topic tells the removal");
	};

	assert_eq!(removed.project, project.identifier);

	let latest: ProjectListResult = client.call_ok("project/list", &json!({})).await;
	assert_eq!(latest.sequence, 5);
}
