//! The search of files and the mentions of a prompt (T-0168), with real repositories.

use crate::agent::tests::script::done;
use crate::agent::tests::script::ends_turn;
use crate::agent::tests::script::print;
use crate::agent::tests::script::texts_of;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::ContentBlock;
use jade_protocol::FileKind;
use jade_protocol::FileSearchResult;
use jade_protocol::FoundFile;
use jade_protocol::MessageRole;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

fn git(folder: &Path, arguments: &[&str]) {
	let mut command = Command::new("git");

	// A hook of Git runs the tests with variables that name its own repository.
	for (name, _) in std::env::vars().filter(|(name, _)| return name.starts_with("GIT_")) {
		command.env_remove(name);
	}

	let status = command.arg("-C").arg(folder).args(arguments).status().expect("git runs");

	assert!(status.success(), "git {arguments:?}");
}

/// Writes `files` under `folder`, each with its name as its text.
fn write(folder: &Path, files: &[&str]) {
	for file in files {
		let path = folder.join(file);

		fs::create_dir_all(path.parent().expect("a file is in a folder")).expect("the folder");
		fs::write(path, file).expect("the file");
	}
}

/// Makes a repository with `files` at `folder`, and commits them.
fn repository(folder: &Path, files: &[&str]) {
	let author = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];

	fs::create_dir_all(folder).expect("the folder");
	git(folder, &["init", "--quiet"]);
	write(folder, files);
	git(folder, &["add", "."]);
	git(folder, &[&author[..], &["commit", "--quiet", "--message", "First"]].concat());
}

fn worktree(repository: &Path, folder: &Path) {
	git(repository, &["worktree", "add", "--quiet", "--detach", &folder.to_string_lossy()]);
}

/// An agent that says in each turn that it edited `files`.
fn edits(files: &[&str]) -> Value {
	let edits = files.iter().enumerate().map(|(number, path)| {
		return print(&json!({
			"type": "update",
			"update": {
				"kind": "session/diff",
				"diff": format!("diff-{number}"),
				"path": path,
				"newText": "new",
			},
		}));
	});

	return json!({ "prompt": edits.chain([done("turnEnded")]).collect::<Vec<_>>() });
}

async fn search(client: &mut Client, session: &SessionIdentifier, query: &str) -> FileSearchResult {
	return loop {
		let found: FileSearchResult = client
			.call_ok("session/search_files", &json!({ "session": session, "query": query }))
			.await;

		if !found.reading {
			break found;
		}
	};
}

fn paths(found: &FileSearchResult) -> Vec<&str> {
	return found.files.iter().map(|file| return file.path.as_str()).collect();
}

/// The first project of a fixture, whose folder the host knows without links.
fn project(fixture: &Fixture) -> PathBuf {
	return fixture.folder("first");
}

/// A session of the first project, after a turn.
async fn session_after_turn(client: &mut Client) -> SessionIdentifier {
	let session = client.create("first").await.identifier;

	client.prompt(&session, "Hi").await.expect("the host takes the prompt");
	client.updates_until(ends_turn).await;

	return session;
}

#[tokio::test]
async fn a_search_finds_paths_of_the_project_and_nothing_that_git_ignores() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;

	repository(&project(&fixture), &[".gitignore", "source/main.rs", ".github/main.yml"]);
	fs::write(project(&fixture).join(".gitignore"), "/target\n*.log\n").expect("the file");
	write(&project(&fixture), &["target/main.rs", "main.log", "source/main_new.rs"]);

	let found: FileSearchResult = client
		.call_ok("project/search_files", &json!({ "project": "first", "query": "main" }))
		.await;

	assert_eq!(paths(&found), ["source/main.rs", ".github/main.yml", "source/main_new.rs"]);
	assert_eq!(found.total, 3);

	let first = FoundFile {
		path: "source/main.rs".to_owned(),
		kind: FileKind::File,
		mention: "@source/main.rs".to_owned(),
		changed: false,
	};

	assert_eq!(found.files[0], first);
}

#[tokio::test]
async fn the_parts_of_a_name_come_in_any_order_and_the_name_counts_before_its_folder() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;

	write(&project(&fixture), &["composer/index.tsx", "composer/Line.tsx", "other/composer.ts", "settings/index.tsx"]);

	let session = client.create("first").await.identifier;

	assert_eq!(paths(&search(&mut client, &session, "index composer").await), ["composer/index.tsx"]);
	assert_eq!(paths(&search(&mut client, &session, "line").await), ["composer/Line.tsx"]);
	assert_eq!(
		paths(&search(&mut client, &session, "Composer").await),
		["composer", "other/composer.ts", "composer/Line.tsx", "composer/index.tsx"]
	);

	// The letters apart from each other find it too, and only when they are one part.
	assert_eq!(paths(&search(&mut client, &session, "setidx").await), ["settings/index.tsx"]);
	assert_eq!(search(&mut client, &session, "set idx").await.total, 0);
}

#[tokio::test]
async fn what_the_session_edited_comes_first() {
	let fixture = Fixture::new(&edits(&["source/zebra_main.rs"]));
	let mut client = fixture.client().await;

	write(&project(&fixture), &[".hidden", "main.rs", "source/main.rs", "source/zebra_main.rs"]);

	let session = session_after_turn(&mut client).await;
	let found = search(&mut client, &session, "main").await;

	assert_eq!(paths(&found), ["source/zebra_main.rs", "main.rs", "source/main.rs"]);
	assert_eq!(found.files.iter().map(|file| return file.changed).collect::<Vec<_>>(), [true, false, false]);

	let start = search(&mut client, &session, "").await;

	assert_eq!(paths(&start), ["source/zebra_main.rs", "main.rs", "source", ".hidden", "source/main.rs"]);
	assert_eq!(start.files[2].kind, FileKind::Folder);
	assert_eq!(start.files[2].mention, "@source/");
}

#[tokio::test]
async fn a_folder_with_several_repositories_gives_those_where_the_session_works_first() {
	let fixture = Fixture::new(&edits(&["Worktrees/task/lib.rs"]));
	let mut client = fixture.client().await;
	let folder = project(&fixture);

	repository(&folder.join("Application"), &["lib.rs", "view.tsx"]);
	repository(&folder.join("Host"), &["lib.rs", "server.rs"]);
	worktree(&folder.join("Host"), &folder.join("Worktrees/other"));
	worktree(&folder.join("Host"), &folder.join("Worktrees/task"));

	let session = session_after_turn(&mut client).await;

	assert_eq!(
		paths(&search(&mut client, &session, "lib").await),
		["Worktrees/task/lib.rs", "Host/lib.rs", "Application/lib.rs", "Worktrees/other/lib.rs"]
	);
	assert_eq!(
		paths(&search(&mut client, &session, "server").await),
		["Worktrees/task/server.rs", "Host/server.rs", "Worktrees/other/server.rs"]
	);
	assert_eq!(paths(&search(&mut client, &session, "view").await), ["Application/view.tsx"]);
}

#[tokio::test]
async fn the_worktree_that_a_session_got_comes_first_before_it_edited_anything() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = project(&fixture).canonicalize().expect("the folder");
	let task = folder.join("Worktrees/task");

	repository(&folder.join("Host"), &["server.rs"]);
	worktree(&folder.join("Host"), &folder.join("Worktrees/other"));
	worktree(&folder.join("Host"), &task);

	let parameters = json!({
		"project": "first",
		"agent": "scripted",
		"worktrees": [{ "type": "existing", "folder": task }],
	});

	let session: Session = client.call_ok("session/create", &parameters).await;

	assert_eq!(
		paths(&search(&mut client, &session.identifier, "server").await),
		["Worktrees/task/server.rs", "Host/server.rs", "Worktrees/other/server.rs"]
	);
}

#[tokio::test]
async fn a_worktree_outside_of_the_folder_counts_once_the_session_works_there() {
	let outside = tempfile::tempdir().expect("a folder");
	let outside = outside.path().canonicalize().expect("the folder");
	let (task, foreign) = (outside.join("task"), outside.join("foreign"));
	let edited = task.join("server.rs");
	let foreign_file = foreign.join("server.rs");
	let fixture = Fixture::new(&edits(&[&edited.to_string_lossy(), &foreign_file.to_string_lossy()]));
	let mut client = fixture.client().await;

	repository(&project(&fixture), &["server.rs"]);
	worktree(&project(&fixture), &task);
	// The agent can edit anywhere, and that makes no other repository a part of the project.
	repository(&foreign, &["server.rs"]);

	let session = session_after_turn(&mut client).await;
	let found = search(&mut client, &session, "server").await;

	assert_eq!(paths(&found), [&*edited.to_string_lossy(), "server.rs"]);
	assert_eq!(found.files[0].mention, format!("@{}", edited.display()));
}

#[tokio::test]
async fn a_worktree_that_its_repository_ignores_counts_once_the_session_works_there() {
	let fixture = Fixture::new(&edits(&[".worktrees/task/server.rs"]));
	let mut client = fixture.client().await;
	let folder = project(&fixture);

	repository(&folder, &["server.rs"]);
	fs::write(folder.join(".gitignore"), ".worktrees\n").expect("the file");
	worktree(&folder, &folder.join(".worktrees/task"));

	let session = session_after_turn(&mut client).await;

	assert_eq!(paths(&search(&mut client, &session, "server").await), [".worktrees/task/server.rs", "server.rs"]);
}

#[tokio::test]
async fn a_link_that_leads_out_of_the_folder_is_not_found() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = project(&fixture).canonicalize().expect("the folder");

	write(&folder, &["notes.md"]);
	write(&fixture.folder("second"), &["secret.md"]);
	symlink(fixture.folder("second"), folder.join("out")).expect("a link");
	symlink(fixture.folder("second").join("secret.md"), folder.join("secret.md")).expect("a link");
	symlink(folder.join("notes.md"), folder.join("linked.md")).expect("a link");

	let session = client.create("first").await.identifier;

	assert_eq!(paths(&search(&mut client, &session, "").await), ["linked.md", "notes.md"]);
}

#[tokio::test]
async fn a_file_that_is_new_is_found_a_moment_later() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	assert_eq!(search(&mut client, &session, "late").await.total, 0);
	write(&project(&fixture), &["late.rs"]);

	// What the host read counts as new for two seconds.
	tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
	assert_eq!(paths(&search(&mut client, &session, "late").await), ["late.rs"]);
}

#[tokio::test]
async fn a_search_without_its_session_or_project_is_refused() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let session = json!({ "session": "none", "query": "" });
	let project = json!({ "project": "none", "query": "" });

	let of_session = client
		.call("session/search_files", &session)
		.await
		.expect_err("no such session");
	let of_project = client
		.call("project/search_files", &project)
		.await
		.expect_err("no such project");

	assert_eq!(of_session.code, error_code::SESSION_NOT_FOUND);
	assert_eq!(of_project.code, error_code::PROJECT_NOT_FOUND);
}

/// A block of text that mentions `path`, written as `mention` at `start`.
fn mentioning(text: &str, path: &str, mention: &str) -> Value {
	let before = text.find(mention).map(|start| return text[..start].encode_utf16().count());
	let start = before.expect("the text has the mention");
	let end = start + mention.encode_utf16().count();

	return json!({
		"type": "text",
		"text": text,
		"mentions": [{ "path": path, "kind": "file", "start": start, "end": end }],
	});
}

#[tokio::test]
async fn a_mention_reaches_the_agent_in_its_text_and_stays_one_in_the_transcript() {
	let fixture = Fixture::new(&json!({ "prompt": ["echo", done("turnEnded")] }));
	let mut client = fixture.client().await;

	write(&project(&fixture), &["source/main.rs"]);

	let session = client.create("first").await.identifier;
	// An emoji has two units of UTF-16, and four bytes.
	let block = mentioning("🙂 Read @source/main.rs, please", "source/main.rs", "@source/main.rs");
	let _: Value = client
		.call_ok("session/prompt", &json!({ "session": session, "prompt": [block] }))
		.await;

	let updates = client.updates_until(ends_turn).await;
	let content = updates.iter().find_map(|update| {
		return match update {
			Update::SessionMessage(message) if message.role == MessageRole::User => message.content.clone(),
			_ => None,
		};
	});

	let Some([ContentBlock::Text(text)]) = content.as_deref() else {
		panic!("the transcript has the text: {content:?}");
	};

	assert_eq!((text.mentions[0].start, text.mentions[0].end), (8, 23));
	assert!(texts_of(&updates, "reply-0").concat().contains("Read @source/main.rs, please"), "{updates:?}");
}

#[tokio::test]
async fn a_mention_outside_of_the_project_fails_the_prompt() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let folder = project(&fixture).canonicalize().expect("the folder");
	let outside = fixture.folder("second").canonicalize().expect("the folder").join("secret");

	write(&fixture.folder("second"), &["secret"]);
	symlink(&outside, folder.join("link")).expect("a link");

	let session = client.create("first").await.identifier;
	let outside = outside.to_string_lossy();
	let cases = [
		(&*outside, format!("@{outside}")),
		("../second/secret", "@../second/secret".to_owned()),
		("gone/../../second/secret", "@gone/../../second/secret".to_owned()),
		("link", "@link".to_owned()),
	];

	for (path, mention) in cases {
		let prompt = json!({ "session": session, "prompt": [mentioning(&mention, path, &mention)] });
		let error = client.call("session/prompt", &prompt).await.expect_err("the host refuses it");

		assert_eq!(error.code, error_code::MENTION_OUTSIDE, "{path}");
	}
}

#[tokio::test]
async fn a_mention_that_the_text_does_not_have_fails_the_prompt() {
	let fixture = Fixture::new(&json!({}));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	let cases = [
		mentioning("Read @other.rs", "main.rs", "@other.rs"),
		mentioning("Read @main.rss", "main.rs", "@main.rs"),
		mentioning("me@main.rs", "main.rs", "@main.rs"),
		json!({ "type": "text", "text": "Hi", "mentions": [{ "path": "main.rs", "kind": "file", "start": 0, "end": 80 }] }),
	];

	for block in cases {
		let prompt = json!({ "session": session, "prompt": [block] });
		let error = client.call("session/prompt", &prompt).await.expect_err("the host refuses it");

		assert_eq!(error.code, error_code::MENTION_INVALID, "{block}");
	}
}

#[tokio::test]
async fn a_mention_of_a_file_that_is_gone_is_taken() {
	let fixture = Fixture::new(&json!({ "prompt": [done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;
	let block = mentioning("Bring back @gone/main.rs", "gone/main.rs", "@gone/main.rs");
	let prompt = json!({ "session": session, "prompt": [block] });

	client.call("session/prompt", &prompt).await.expect("the host takes it");
}
