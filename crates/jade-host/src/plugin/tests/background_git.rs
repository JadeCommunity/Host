//! Git as a program that runs beside a plugin.

use super::background::Background;
use crate::plugin::PluginLimits;
use crate::plugin::background::git::checked_arguments;
use serde_json::json;
use std::fs;
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::thread;

const DECLARED: &str = "interfaces = [\"background-programs\"]\nprograms = [\"git\"]";

fn checked(arguments: &[&str]) -> Option<Vec<String>> {
	return checked_arguments("git", arguments.iter().map(|argument| return (*argument).to_owned()).collect());
}

#[test]
fn commands_that_show_changes_run_no_program_of_the_repository() {
	assert_eq!(
		checked(&["diff", "--numstat", "--", "--textconv"]).expect("the arguments"),
		["diff", "--no-ext-diff", "--no-textconv", "--numstat", "--", "--textconv"]
	);
	assert_eq!(checked(&["status", "--porcelain=v2"]).expect("the arguments"), ["status", "--porcelain=v2"]);
}

#[test]
fn arguments_that_undo_the_checks_are_refused() {
	for arguments in [
		&["-C", "/", "status"][..],
		&["-c", "core.fsmonitor=program", "status"],
		&["--git-dir=/other/.git", "log"],
		&["diff", "--ext-diff"],
		&["log", "--patch", "--textconv"],
		&[],
	] {
		assert_eq!(checked(arguments), None, "{arguments:?}");
	}
}

#[test]
fn arguments_of_other_programs_stay() {
	assert_eq!(checked_arguments("gh", vec!["--version".to_owned()]), Some(vec!["--version".to_owned()]));
}

#[tokio::test]
async fn git_shows_a_change_without_the_programs_that_the_repository_names() {
	let background = Background::new();
	let script = "
		git init --quiet . && echo one > file && git add file
		git -c user.name=Test -c user.email=test@example.com commit --quiet --message First
		echo two > file
		echo 'file diff=driver' > .gitattributes
		git config diff.external 'touch external;'
		git config diff.driver.command 'touch driver;'
		git config diff.driver.textconv 'touch textconv; cat'
		git config core.fsmonitor 'touch monitor;'
	";

	let made = background.start("sh", &["-c", script], json!({})).await;

	assert_eq!(background.ended(made).await["outcome"], json!({ "tag": "exited", "val": 0 }));

	let status = background
		.start("git", &["status", "--porcelain", "--untracked-files=no"], json!({}))
		.await;
	let changes = background.start("git", &["diff", "--numstat"], json!({})).await;
	let patch = background.start("git", &["diff"], json!({})).await;
	let moved = background
		.ask(json!(["start", "git", ["-C", "/", "status"], background.folder, {}]))
		.await;

	assert_eq!(background.output(status).await, " M file\n");
	assert_eq!(background.output(changes).await, "1\t1\tfile\n");
	assert_eq!(background.output(patch).await, "diff --git a/fil");
	assert_eq!(moved, "argument-refused");

	for program in ["external", "driver", "textconv", "monitor"] {
		assert!(!background.folder.join(program).exists(), "{program} ran");
	}
}

#[tokio::test]
async fn git_that_needs_a_password_fails_and_asks_nobody() {
	let home = tempfile::tempdir().expect("a temporary folder");
	let asked = home.path().join("asked");
	let ask = format!("!touch '{}'", asked.display());
	let configuration = format!(
		"[credential]\n\thelper = \"{ask}\"\n[credential \"http://127.0.0.1\"]\n\thelper = \"{ask}\"\n\
		[core]\n\taskPass = /usr/bin/true\n"
	);

	fs::write(home.path().join(".gitconfig"), configuration).expect("the configuration");

	let server = TcpListener::bind("127.0.0.1:0").expect("a server");
	let address = format!("http://{}/repository", server.local_addr().expect("an address"));

	thread::spawn(move || {
		for connection in server.incoming() {
			let mut connection = connection.expect("a connection");
			let _ = connection.read(&mut [0; 4096]);
			let _ = connection.write_all(
				b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
			);
		}
	});

	let home = home.path().to_string_lossy();
	let background = Background::with(DECLARED, &["server"], &[("HOME", &home)], PluginLimits::default());
	let program = background.start("git", &["ls-remote", &address], json!({})).await;
	let ended = background.ended(program).await;
	let error = ended["standardError"].as_str().expect("a text");

	assert_eq!(ended["outcome"], json!({ "tag": "exited", "val": 128 }), "{ended}");
	assert!(error.contains("terminal prompts disabled"), "{error}");
	assert!(!asked.exists(), "a credential helper ran");
}
