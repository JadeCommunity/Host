//! Plugins that start programs beside themselves (T-0241), in the `jade` binary: the
//! host knows the folders of the person, and no program outlives the plugin or
//! the host. The default plugin `git` is one of them (T-0243).

use client::Client;
use jade_protocol::ChangeMarks;
use jade_protocol::ChangesSnapshot;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SessionMarks;
use jade_protocol::Update;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use support::LIMIT;
use support::Sandbox;
use tokio::time::timeout;

mod client;
mod support;

const MANIFEST: &str = r#"
identifier = "watcher"
name = "Watcher"
version = "0.1.0"
host_api_version = "0.7.1"
interfaces = ["background-programs"]
programs = ["git"]
server = "server.js"

[[agents]]
identifier = "watcher"
name = "Watcher"
program = "sh"
"#;

/// With each detection it asks git about the project, and starts a program that
/// never ends. It writes what it hears to its log.
const SOURCE: &str = r#"
import { read, start } from "jade:host/background-programs";

const limits = { timeoutMilliseconds: 60_000, outputBytes: 1024 };

export const agents = { detect: () => {
	start("git", ["status", "--porcelain"], "PROJECT", limits);
	start("sh", ["-c", "true"], "/", limits);
	start("sh", ["-c", "sleep 600 & echo $! > process.new; mv process.new process; wait"], "PROJECT", limits);

	return { signIn: { tag: "unknown" }, support: { tag: "supported" } };
} };

export const programEvents = { onEnded: ({ program, outcome }) => {
	const output = read(program, 0, 100);

	console.log(outcome.tag, output ? new TextDecoder().decode(output) : "nothing");
} };
"#;

/// A plugin that shows with git what changed in the folder of a session.
const VIEW_MANIFEST: &str = r#"
identifier = "watcher"
name = "Watcher"
version = "0.1.0"
host_api_version = "0.7.2"
interfaces = ["background-programs"]
programs = ["git"]
server = "server.js"

[[views]]
kind = "changes"
name = "Changes"
"#;

const VIEW_SOURCE: &str = r#"
import { answerFile, answerLook, fail } from "jade:host/changes";
import { read, release, start } from "jade:host/background-programs";

const limits = { timeoutMilliseconds: 60_000, outputBytes: 1024 * 1024 };
const running = new Map();

export const agents = { detect: () => { throw new Error("there is no agent"); } };

export const changeEvents = {
	onLook: (look) => {
		running.set(start("git", ["diff", "--numstat", "HEAD"], look.folder, limits), (program) => {
			const [linesAdded, linesRemoved, path] = new TextDecoder().decode(read(program, 0, 1000)).trim().split("\t");
			const lines = { linesAdded: Number(linesAdded), linesRemoved: Number(linesRemoved) };
			const edited = { files: [{ path, change: "modified", ...lines }], count: 1, ...lines };

			release(program);
			answerLook(look.number, JSON.stringify({
				marks: lines, repositories: [{ folder: look.folder, name: "project", comparedWith: "HEAD", edited }],
			}));
		});
	},
	onFile: ({ number, repository, path }) => {
		running.set(start("git", ["diff", "HEAD", "--", path], repository, limits), (program) => {
			answerFile(number, { tag: "patch", val: program });
		});
	},
};

export const programEvents = { onEnded: ({ program }) => running.get(program)(program) };
"#;

fn wait_until(what: &str, holds: impl Fn() -> bool) {
	let started = Instant::now();

	while !holds() {
		assert!(started.elapsed() < LIMIT, "{what}");
		thread::sleep(Duration::from_millis(50));
	}
}

fn runs(process: &str) -> bool {
	return Command::new("kill")
		.args(["-0", process])
		.stderr(Stdio::null())
		.status()
		.expect("kill runs")
		.success();
}

/// The process that the plugin started in `project` and that never ends.
fn endless_process(project: &Path) -> String {
	let file = project.join("process");

	wait_until("the program runs", || return file.exists());

	let process = fs::read_to_string(&file).expect("the process").trim().to_owned();

	fs::remove_file(file).expect("the file goes");

	return process;
}

fn install(sandbox: &Sandbox, manifest: &str, source: &str) -> PathBuf {
	let project = install_project(sandbox);
	let plugin = sandbox.plugins().join("watcher");

	fs::create_dir_all(&plugin).expect("a folder");
	fs::write(plugin.join("plugin.toml"), manifest).expect("the manifest");
	fs::write(plugin.join("server.js"), source.replace("PROJECT", &project.display().to_string())).expect("the server");

	return project;
}

/// Makes a repository with a new file, and a host that finds the programs of the test.
fn install_project(sandbox: &Sandbox) -> PathBuf {
	let root = sandbox.directory.path();
	let (project, configuration) = (root.join("project"), root.join("configuration/jade"));
	let path = std::env::var("PATH").expect("a PATH");

	for folder in [&project, &configuration] {
		fs::create_dir_all(folder).expect("a folder");
	}

	fs::write(configuration.join("config.toml"), format!("[environment.replace]\nPATH = {path:?}\n"))
		.expect("the configuration");

	let made = Command::new("git")
		.args(["init", "--quiet"])
		.arg(&project)
		.env_remove("GIT_DIR")
		.status()
		.expect("git runs");

	assert!(made.success());
	fs::write(project.join("new"), "").expect("a file");

	return project;
}

#[tokio::test(flavor = "multi_thread")]
async fn program_ends_with_its_plugin_and_with_the_host() {
	let sandbox = Sandbox::new();
	let project = install(&sandbox, MANIFEST, SOURCE);
	let log = sandbox.state().join("logs/plugins.log");
	let logged = |line: &str| return fs::read_to_string(&log).is_ok_and(|log| return log.contains(line));

	let mut host = sandbox.start_host();
	let mut client = Client::connect(&sandbox.socket(), "test").await;

	// The plugin was detected before there was a project, so it may use no folder.
	client.call(SUBSCRIBE_METHOD, json!({ "topic": "agents" })).await;
	client.next_update().await;
	wait_until("the folder is refused", || return logged("watcher information: folder-refused nothing"));
	assert!(!project.join("process").exists());

	client.call("project/add", json!({ "folder": project })).await;
	client.call("agent/refresh", json!({})).await;
	wait_until("git answers", || return logged("watcher information: exited ?? new"));

	let first = endless_process(&project);

	assert!(runs(&first));

	client
		.call("plugin/switch", json!({ "plugin": "watcher", "enabled": false }))
		.await;
	wait_until("the program ends with its plugin", || return !runs(&first));

	client
		.call("plugin/switch", json!({ "plugin": "watcher", "enabled": true }))
		.await;

	let second = endless_process(&project);

	assert!(runs(&second));

	let stopped = sandbox.run("stop");

	assert!(stopped.status.success(), "{}", support::text(&stopped.stderr));
	host.child.wait().expect("the host ends");
	wait_until("the program ends with the host", || return !runs(&second));
}

/// Adds an agent that runs `script` in a shell, so that a session can start.
fn install_agent(sandbox: &Sandbox, script: &str) {
	const AGENT: &str = r#"
identifier = "scripted"
name = "Scripted"
version = "0.1.0"
host_api_version = "0.7.0"
exports = ["driver"]
component = "plugin.wasm"

[[agents]]
identifier = "shell"
name = "Shell agent"
program = "sh"
arguments = ["-c", '''SCRIPT''']
"#;

	let folder = sandbox.plugins().join("scripted");
	let component = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../../target/test-plugins/wasm32-wasip2/debug/jade_test_plugin_scripted.wasm");

	fs::create_dir_all(&folder).expect("a folder");
	fs::write(folder.join("plugin.toml"), AGENT.replace("SCRIPT", script)).expect("the manifest");
	fs::copy(component, folder.join("plugin.wasm")).expect("the plugin, which the script of nextest builds");
}

fn commit(project: &Path) {
	for arguments in [&["add", "file"][..], &["commit", "--quiet", "--message", "First"]] {
		let status = Command::new("git")
			.arg("-C")
			.arg(project)
			.args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
			.args(arguments)
			.env_remove("GIT_DIR")
			.env_remove("GIT_INDEX_FILE")
			.status()
			.expect("git runs");

		assert!(status.success(), "{arguments:?}");
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_shows_with_git_what_changed_where_a_session_works() {
	let sandbox = Sandbox::new();
	let project = install(&sandbox, VIEW_MANIFEST, VIEW_SOURCE);
	let file = project.join("file");

	install_agent(&sandbox, "sleep 600");
	fs::write(&file, "one\n").expect("the file");
	commit(&project);
	fs::write(&file, "two\n").expect("the file");

	let _host = sandbox.start_host();
	let mut client = Client::connect(&sandbox.socket(), "test").await;
	let added = client.call("project/add", json!({ "folder": project })).await;
	let session = client
		.call("session/create", json!({ "project": added["identifier"], "agent": "shell" }))
		.await;

	let session = session["identifier"].as_str().expect("an identifier");
	let topic = format!("changes/watcher/uncommitted/{session}");

	client.call(SUBSCRIBE_METHOD, json!({ "topic": topic })).await;

	let repository = loop {
		if let Update::ChangesSnapshot(ChangesSnapshot { repositories: Some(mut repositories), problem: None }) =
			client.next_update().await
		{
			break repositories.remove(0);
		}
	};

	assert_eq!((repository.edited.lines_added, repository.edited.files[0].path.as_str()), (1, "file"));

	let request = json!({
		"plugin": "watcher", "session": session, "comparison": "uncommitted", "repository": repository.folder,
		"path": "file",
	});

	let read = client.call("changes/read_file", request).await;

	assert_eq!(read["content"]["type"], "patch");
	assert!(
		read["content"]["patch"]
			.as_str()
			.is_some_and(|patch| return patch.ends_with("-one\n+two\n")),
		"{read}"
	);
}

/// The next marks of a session.
async fn next_marks(client: &mut Client) -> Option<ChangeMarks> {
	loop {
		if let Update::ViewsMarks(SessionMarks { marks, .. }) = client.next_update().await {
			return marks;
		}
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn default_plugin_git_marks_a_session_until_somebody_turns_it_off() {
	/// For a prompt it edits the file of the project, and says so.
	const AGENT: &str = r#"while read -r line; do
	case "$line" in
	*'"type":"prompt"'*)
		echo two > file
		echo '{"type":"update","update":{"kind":"session/diff","session":"","diff":"1","path":"file","newText":"two"}}'
		echo '{"type":"done","reason":"turnEnded"}'
		;;
	esac
done"#;

	let sandbox = Sandbox::new();
	let project = install_project(&sandbox);

	install_agent(&sandbox, AGENT);
	fs::write(project.join("file"), "one\n").expect("the file");
	commit(&project);

	let _host = sandbox.start_host();
	let mut client = Client::connect(&sandbox.socket(), "test").await;
	let added = client.call("project/add", json!({ "folder": project })).await;

	client.call(SUBSCRIBE_METHOD, json!({ "topic": "views" })).await;

	let session = client
		.call("session/create", json!({ "project": added["identifier"], "agent": "shell" }))
		.await;

	let prompt = json!([{ "type": "text", "text": "Work" }]);

	client
		.call("session/prompt", json!({ "session": session["identifier"], "prompt": prompt }))
		.await;

	let marks = next_marks(&mut client).await.expect("the session has marks");

	// The other new file is none that the agent named.
	assert_eq!((marks.lines_added, marks.lines_removed, marks.worktrees), (1, 1, 0));
	assert!(marks.branch.is_some());

	client.call("plugin/switch", json!({ "plugin": "git", "enabled": false })).await;

	loop {
		if let Update::ViewsSnapshot(views) = client.next_update().await
			&& views.views.is_empty()
		{
			assert_eq!(views.marks, []);
			break;
		}
	}

	let report = support::text(&sandbox.run("status").stdout);

	assert!(
		report
			.lines()
			.any(|line| return line.starts_with("  git ") && line.ends_with(" (off)")),
		"{report}"
	);
}

/// Two sessions work in one worktree, so its changes are "others" for the first one. Once
/// the second one is deleted, they are its own.
#[tokio::test(flavor = "multi_thread")]
async fn default_plugin_git_forgets_a_session_that_is_deleted() {
	/// For a prompt it edits the file of the worktree, and says so.
	const AGENT: &str = r#"cd ../topic
while read -r line; do
	case "$line" in
	*'"type":"prompt"'*)
		echo two > file
		echo '{"type":"update","update":{"kind":"session/diff","session":"","diff":"1","path":"'"$(pwd -P)"'/file","newText":"two"}}'
		echo '{"type":"done","reason":"turnEnded"}'
		;;
	esac
done"#;

	let sandbox = Sandbox::new();
	let project = install_project(&sandbox);
	let worktree = sandbox.directory.path().join("topic");

	install_agent(&sandbox, AGENT);
	fs::write(project.join("file"), "one\n").expect("the file");
	commit(&project);

	let made = Command::new("git")
		.arg("-C")
		.arg(&project)
		.args(["worktree", "add", "--quiet", "-b", "topic"])
		.arg(&worktree)
		.env_remove("GIT_DIR")
		.env_remove("GIT_INDEX_FILE")
		.status()
		.expect("git runs");

	assert!(made.success());

	let _host = sandbox.start_host();
	let mut client = Client::connect(&sandbox.socket(), "test").await;
	let mut sessions = Vec::new();

	client.call(SUBSCRIBE_METHOD, json!({ "topic": "views" })).await;

	for folder in [&worktree, &project] {
		let added = client.call("project/add", json!({ "folder": folder })).await;
		let session = client
			.call("session/create", json!({ "project": added["identifier"], "agent": "shell" }))
			.await;

		sessions.push(session["identifier"].clone());
	}

	let [first, second] = sessions.as_slice() else {
		panic!("there are two sessions");
	};

	let prompt = json!([{ "type": "text", "text": "Work" }]);

	client
		.call("session/prompt", json!({ "session": second, "prompt": prompt }))
		.await;
	next_marks(&mut client).await.expect("the second session has marks");

	let first = first.as_str().expect("an identifier");
	let changes = json!({ "plugin": "git", "session": first, "comparison": "mainBranch" });

	client
		.call(SUBSCRIBE_METHOD, json!({ "topic": format!("changes/git/mainBranch/{first}") }))
		.await;

	assert_eq!(next_counts(&mut client).await, (0, Some(1)), "the second session edited the file");

	let agreed = json!({ "works": false, "started": 0, "startedWorking": 0 });

	client
		.call("session/delete", json!({ "session": second, "agreed": agreed }))
		.await;

	// The plugin hears of it beside the answer to the client, so an early look can still see both.
	let started = Instant::now();

	loop {
		client.call("changes/refresh", changes.clone()).await;

		let counts = timeout(Duration::from_millis(500), next_counts(&mut client)).await;

		if counts == Ok((1, None)) {
			return;
		}

		assert!(started.elapsed() < LIMIT, "{counts:?}");
	}
}

/// How many files of the first repository the session edited, and how many others changed.
async fn next_counts(client: &mut Client) -> (u64, Option<u64>) {
	loop {
		if let Update::ChangesSnapshot(ChangesSnapshot { repositories: Some(repositories), .. }) =
			client.next_update().await
			&& let Some(repository) = repositories.first()
		{
			return (repository.edited.count, repository.others.as_ref().map(|others| return others.count));
		}
	}
}
