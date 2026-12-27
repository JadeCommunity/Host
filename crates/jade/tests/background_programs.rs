//! A plugin that starts programs beside itself (T-0241), in the `jade` binary: the
//! host knows the folders of the person, and no program outlives the plugin or
//! the host.

use client::Client;
use jade_protocol::SUBSCRIBE_METHOD;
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

fn install(sandbox: &Sandbox) -> PathBuf {
	let root = sandbox.directory.path();
	let (project, plugin) = (root.join("project"), sandbox.plugins().join("watcher"));
	let configuration = root.join("configuration/jade");
	let path = std::env::var("PATH").expect("a PATH");

	for folder in [&project, &plugin, &configuration] {
		fs::create_dir_all(folder).expect("a folder");
	}

	fs::write(plugin.join("plugin.toml"), MANIFEST).expect("the manifest");
	fs::write(plugin.join("server.js"), SOURCE.replace("PROJECT", &project.display().to_string())).expect("the server");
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
	let project = install(&sandbox);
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
