//! An agent that starts others with `jade mcp`, on a host that gets killed
//! (T-0200). It runs the `jade` binary, with a script as the agent, which the
//! plugin of `test-plugins/scripted` drives.

use client::Client;
use jade_host::event_log::EVENT_LOG_FILE_NAME;
use jade_protocol::MessageRole;
use jade_protocol::Project;
use jade_protocol::SUBSCRIBE_METHOD;
use jade_protocol::SenderPurpose;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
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

/// The agent. For a prompt of the person it starts sessions through `jade mcp`,
/// which start one more each, and those answer after a moment. For anything else,
/// such as a report, it says so and ends its turn. It keeps every prompt, and ends
/// when its input ends, as Pi does when the host is gone.
const AGENT: &str = r#"#!/bin/sh
call() {
	printf '{"jsonrpc":"2.0","id":%s,"method":"tools/call","params":{"name":"start","arguments":{"title":"%s","brief":"%s"}}}\n' "$1" "$2" "$3"
}

tools() {
	"$JADE_PROGRAM" mcp >> 'KEPT.answers' 2>&1
}

echo '{"type":"session","identifier":"agent"}'

while read -r line; do
	case "$line" in
	*'"type":"prompt"'*) printf '%s\n' "$line" >> 'KEPT' ;;
	*) continue ;;
	esac

	case "$line" in
	*'the brief below.'*'> answer'*)
		sleep "0.0$(($$ % 7 + 2))"
		echo '{"type":"text","text":"the answer"}'
		;;
	*'the brief below.'*'> delegate'*) call 1 below answer | tools ;;
	*'Report of the session'*) echo '{"type":"text","text":"the result"}' ;;
	*begin*)
		round=$(printf '%s' "$line" | sed 's/.*begin-\([0-9]*\).*/\1/')
		for task in STARTED; do call "$task" "task-$round-$task" delegate; done | tools
		;;
	esac

	echo '{"type":"done","reason":"turnEnded"}'
done
"#;

/// Prints what the hosts of a sandbox decided when the test fails.
struct Events<'a> {
	sandbox: &'a Sandbox,
}

impl Drop for Events<'_> {
	fn drop(&mut self) {
		if !thread::panicking() {
			return;
		}

		let path = self.sandbox.state().join("logs").join(EVENT_LOG_FILE_NAME);

		match fs::read_to_string(&path) {
			Ok(events) => eprintln!("the events of the hosts:\n{events}"),
			Err(error) => eprintln!("the events of the hosts cannot be read: {error}"),
		}
	}
}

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

/// Lets every session go on until none works and nothing waits in any, twice in a
/// row. A session can end its turn just after its parent was looked at, which then
/// gets a report.
async fn until_quiet(sandbox: &Sandbox) {
	let deadline = Instant::now() + LIMIT;
	let mut was_quiet = false;

	loop {
		let mut is_quiet = true;

		for session in sessions(sandbox).await {
			client(sandbox)
				.await
				.call("queue/continue", json!({ "session": session.identifier }))
				.await;

			let snapshot = snapshot(sandbox, &session.identifier).await;

			is_quiet &= snapshot.details.state != SessionState::Working && snapshot.queue.is_default();
		}

		if is_quiet && was_quiet {
			return;
		}

		was_quiet = is_quiet;

		tokio::time::sleep(Duration::from_millis(200)).await;

		assert!(Instant::now() < deadline, "the sessions still work after {LIMIT:?}");
	}
}

/// The host is killed at another moment in each round: while agents start others,
/// while they work, after they ended and while their parents hear of it. In the end
/// each parent was told of every session that it started and that got its brief,
/// once.
#[test]
fn a_host_that_is_killed_loses_no_report_and_tells_none_twice() {
	const ROUNDS: u64 = 14;

	let sandbox = Sandbox::new();
	let _events = Events { sandbox: &sandbox };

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

	let (told, briefed, errors) = runtime.block_on(async {
		// The last round ends in peace, also on a machine where the others never got far.
		begin(&sandbox, &parent, ROUNDS).await;
		until_quiet(&sandbox).await;

		let mut told = Vec::new();
		let mut briefed = Vec::new();

		// A session that the host could not save says so here alone.
		let mut errors = Vec::new();

		for session in sessions(&sandbox).await {
			let snapshot = snapshot(&sandbox, &session.identifier).await;
			let prompts = prompts(&snapshot);

			// A message has one sender for each block.
			for (sender, block) in prompts
				.iter()
				.flat_map(|message| return message.senders.iter().zip(&message.content))
			{
				if sender.purpose == SenderPurpose::Report {
					let turn = sender.turn.clone().expect("a report says which time it is about");

					told.push((session.identifier.clone(), sender.session.clone(), (turn, format!("{block:?}"))));
				}
			}

			if let Some(error) = session.error {
				errors.push(format!("{}: {error:?}", session.identifier));
			}

			if let Some(parent) = session.parent.filter(|_| return !prompts.is_empty()) {
				briefed.push((parent, session.identifier));
			}
		}

		return (told, briefed, errors);
	});

	let answers = fs::read_to_string(sandbox.directory.path().join("kept.jsonl.answers")).unwrap_or_default();
	let below = briefed.iter().filter(|(starter, _)| return *starter != parent).count();

	assert!(briefed.len() - below >= STARTED && below >= STARTED, "sessions started at both levels: {answers}");

	for (starter, started) in &briefed {
		let reports: Vec<_> = told
			.iter()
			.filter(|(reader, session, _)| return (reader, session) == (starter, started))
			.map(|(_, _, report)| return report)
			.collect();

		assert!(!reports.is_empty(), "{starter} heard of {started}, and the sessions have the errors {errors:?}");

		// The person goes on with a session after a report that a kill cut it short, and the parent hears the result of that
		// too. No report repeats one before it.
		for pair in reports.windows(2) {
			let [(before, _), (after, text)] = pair else {
				unreachable!("two reports");
			};

			let end = before.ended_at.unwrap_or(before.started_at);

			assert!(end <= after.started_at, "two reports about one time: {pair:?}");
			assert!(text.contains(" You heard before that it did not finish, "), "{pair:?}");
		}
	}

	assert!(
		told.iter()
			.all(|(reader, session, _)| return briefed.contains(&(reader.clone(), session.clone()))),
		"nobody heard of another session"
	);

	// A report that reached the agent just before a kill is in the transcript, and never comes again.
	let read = fs::read_to_string(sandbox.directory.path().join("kept.jsonl")).expect("the agent kept its prompts");

	for (_, session) in &briefed {
		let count = read.matches(&format!("({session}), which you started. It ")).count();

		assert!(count <= 1, "the agent got the report of {session} {count} times");
	}
}
