//! An agent that starts others with `jade mcp`, on a host that gets killed
//! (T-0200). It runs the `jade` binary, with a script as the agent, which the
//! plugin of `test-plugins/scripted` drives.

use client::Client;
use jade_protocol::MessageRole;
use jade_protocol::Project;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SenderPurpose;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::SessionSnapshot;
use jade_protocol::TranscriptEntry;
use jade_protocol::TranscriptMessage;
use jade_protocol::Update;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use support::LIMIT;
use support::Sandbox;
use tokio::runtime::Runtime;

mod client;
mod support;

/// How many sessions the agent starts for each prompt of the person.
const STARTED: usize = 3;

/// The plugin of the agent, which asks for what `jade mcp` needs.
const MANIFEST: &str = r#"
identifier = "scripted"
name = "Scripted"
version = "0.1.0"
host_api_version = "0.7.0"
exports = ["driver"]
component = "plugin.wasm"

[[agents]]
identifier = "scripted"
name = "Scripted agent"
program = "scripted-agent"
session_tools = true
"#;

/// The agent. For a prompt with the word `begin` it starts sessions through
/// `jade mcp`, as one that a session started it answers after a moment, and
/// otherwise it only ends its turn. It keeps every prompt, and ends when its input
/// ends, as Pi does when the host is gone.
const AGENT: &str = r#"#!/bin/sh
call() {
	printf '{"jsonrpc":"2.0","id":%s,"method":"tools/call","params":{"name":"start","arguments":{"title":"%s","brief":"answer"}}}\n' "$1" "$2"
}

echo '{"type":"session","identifier":"agent"}'

while read -r line; do
	case "$line" in
	*'"type":"prompt"'*) printf '%s\n' "$line" >> 'KEPT' ;;
	*) continue ;;
	esac

	case "$line" in
	*begin*)
		round=$(printf '%s' "$line" | sed 's/.*begin-\([0-9]*\).*/\1/')
		for task in STARTED; do call "$task" "task-$round-$task"; done | "$JADE_PROGRAM" mcp >> 'KEPT.answers' 2>&1
		;;
	*'started you, with the brief below.'*)
		sleep "0.0$(($$ % 7 + 2))"
		echo '{"type":"text","text":"the answer"}'
		;;
	esac

	echo '{"type":"done","reason":"turnEnded"}'
done
"#;

fn install_agent(sandbox: &Sandbox) {
	let programs = sandbox.directory.path().join("programs");
	let plugin = sandbox.directory.path().join("plugins/scripted");
	let component = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../../target/test-plugins/wasm32-wasip2/debug/jade_test_plugin_scripted.wasm");
	let configuration = sandbox.directory.path().join("configuration/jade");
	let kept = sandbox.directory.path().join("kept.jsonl");
	let tasks: Vec<String> = (0..STARTED).map(|task| return task.to_string()).collect();

	fs::create_dir_all(&plugin).expect("the folder of the plugin");
	fs::write(plugin.join("plugin.toml"), MANIFEST).expect("the manifest");
	fs::copy(component, plugin.join("plugin.wasm")).expect("the plugin, which the script of nextest builds");

	fs::create_dir_all(&programs).expect("the folder of the programs");
	fs::create_dir_all(&configuration).expect("the folder of the configuration");

	let program = programs.join("scripted-agent");
	let script = AGENT
		.replace("KEPT", &kept.display().to_string())
		.replace("STARTED", &tasks.join(" "));

	fs::write(&program, script).expect("the agent");
	fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the agent can run");

	let path = format!("{}:/usr/bin:/bin", programs.display());

	fs::write(configuration.join("config.toml"), format!("[environment.replace]\nPATH = \"{path}\"\n"))
		.expect("the configuration");
}

/// A client of the host of the sandbox that runs now.
async fn client(sandbox: &Sandbox) -> Client {
	return Client::connect(&sandbox.socket(), "test").await;
}

async fn create_session(sandbox: &Sandbox) -> SessionIdentifier {
	let mut client = client(sandbox).await;
	let project = client.call("project/add", json!({ "folder": sandbox.directory.path() })).await;
	let project: Project = serde_json::from_value(project).expect("the project decodes");
	let session = client
		.call("session/create", json!({ "project": project.identifier, "agent": "scripted" }))
		.await;
	let session: Session = serde_json::from_value(session).expect("the session decodes");

	return session.identifier;
}

/// The person asks the agent of `parent` to start sessions.
async fn begin(sandbox: &Sandbox, parent: &SessionIdentifier, round: u64) {
	let text = json!([{ "type": "text", "text": format!("begin-{round}.") }]);

	client(sandbox)
		.await
		.call("session/prompt", json!({ "session": parent, "prompt": text }))
		.await;
}

async fn sessions(sandbox: &Sandbox) -> Vec<Session> {
	let list = client(sandbox).await.call("session/list", json!({})).await;
	let list: SessionListResult = serde_json::from_value(list).expect("the list decodes");

	return list.sessions;
}

async fn snapshot(sandbox: &Sandbox, session: &SessionIdentifier) -> SessionSnapshot {
	let mut client = client(sandbox).await;

	client
		.call(SUBSCRIBE_METHOD, json!({ "topic": format!("session/{session}") }))
		.await;

	let Update::SessionSnapshot(snapshot) = client.next_update().await else {
		panic!("the session does not start with its snapshot");
	};

	return *snapshot;
}

/// The messages of the role `user`, which the person or another session wrote.
fn prompts(snapshot: &SessionSnapshot) -> Vec<&TranscriptMessage> {
	return snapshot
		.transcript
		.iter()
		.filter_map(|entry| {
			return match entry {
				TranscriptEntry::Message(message) if message.role == MessageRole::User => Some(message),
				_ => None,
			};
		})
		.collect();
}

/// Lets the queue of `parent` go on until nothing works and nothing waits.
async fn until_quiet(sandbox: &Sandbox, parent: &SessionIdentifier) {
	let deadline = Instant::now() + LIMIT;

	loop {
		client(sandbox).await.call("queue/continue", json!({ "session": parent })).await;

		tokio::time::sleep(Duration::from_millis(200)).await;

		let works = sessions(sandbox)
			.await
			.iter()
			.any(|session| return session.state == jade_protocol::SessionState::Working);

		if !works && snapshot(sandbox, parent).await.queue.is_default() {
			return;
		}

		assert!(Instant::now() < deadline, "the sessions still work after {LIMIT:?}");
	}
}

/// The host is killed at another moment in each round: while the agent starts
/// others, while they work, after they ended and while their parent hears of it.
/// In the end the parent was told of every session that got its brief, once.
#[test]
fn a_host_that_is_killed_loses_no_report_and_tells_none_twice() {
	const ROUNDS: u64 = 14;

	let sandbox = Sandbox::new();
	install_agent(&sandbox);

	let runtime = Runtime::new().expect("a Tokio runtime");
	let mut host = sandbox.start_host();
	let parent = runtime.block_on(create_session(&sandbox));

	for round in 0..ROUNDS {
		runtime.block_on(begin(&sandbox, &parent, round));
		thread::sleep(Duration::from_millis(8 * round));
		host.child.kill().expect("the host is killed");
		host.child.wait().expect("the host can be waited for");
		host = sandbox.start_host();
	}

	let (told, briefed) = runtime.block_on(async {
		// The last round ends in peace, also on a machine where the others never got far.
		begin(&sandbox, &parent, ROUNDS).await;
		until_quiet(&sandbox, &parent).await;

		let told: Vec<SessionIdentifier> = prompts(&snapshot(&sandbox, &parent).await)
			.into_iter()
			.flat_map(|message| return message.senders.clone())
			.filter(|sender| return sender.purpose == SenderPurpose::Report)
			.map(|sender| return sender.session)
			.collect();

		let mut briefed = Vec::new();

		for session in sessions(&sandbox).await {
			if session.parent.is_some() && !prompts(&snapshot(&sandbox, &session.identifier).await).is_empty() {
				briefed.push(session.identifier);
			}
		}

		return (told, briefed);
	});

	let answers = fs::read_to_string(sandbox.directory.path().join("kept.jsonl.answers")).unwrap_or_default();

	assert!(briefed.len() >= STARTED, "the agent started sessions: {answers}");

	for session in &briefed {
		let count = told.iter().filter(|told| return *told == session).count();

		assert_eq!(count, 1, "the parent heard once of {session}: {told:?}");
	}

	assert_eq!(told.len(), briefed.len(), "it heard of no other session");

	// A report that reached the agent just before a kill is in the transcript, and never comes again.
	let read = fs::read_to_string(sandbox.directory.path().join("kept.jsonl")).expect("the agent kept its prompts");

	for session in &briefed {
		let count = read.matches(&format!("({session}), which you started. It ")).count();

		assert!(count <= 1, "the agent got the report of {session} {count} times");
	}
}
