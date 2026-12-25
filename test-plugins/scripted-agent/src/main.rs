//! An agent for the tests of the driver runtime in `jade-host`, which the
//! plugin of `test-plugins/scripted` drives.
//!
//! It runs with `--script <file>`, and with `--resume <identifier>` when the
//! session resumes. The file is a JSON object that maps the `type` of a line
//! the agent reads, such as `start`, `prompt`, `cancel` or `configure`, to
//! the steps it then takes, in order:
//!
//! - `{"print": <text>}` writes the text and a line feed to the standard
//!   output, as it is;
//! - `{"standardError": <text>}` writes it to the standard error;
//! - `"echo"` writes the line it read as the text of the reply,
//!   `{"type":"text","text":<line>}`;
//! - `{"keep": <path>}` adds the line it read to the end of the file, which
//!   outlives the agent;
//! - `{"sleep": <milliseconds>}` waits;
//! - `{"exit": <code>}` ends the agent;
//! - `{"processFile": <path>}` writes the agent's process identifier to the file;
//! - `{"background": <path>}` starts `sleep 60` and writes its process
//!   identifier to the file.
//!
//! Before the steps of `start`, a resumed agent prints
//! `{"type":"resumed","identifier":…}`. The agent ends when its input ends.

use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::fs::OpenOptions;
use std::io;
use std::io::BufRead;
use std::io::Write;
use std::process;
use std::process::Command;
use std::process::Stdio;
use std::thread;
use std::time::Duration;

/// One step of the script.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Step {
	Print(String),
	Echo,
	Keep(String),
	StandardError(String),
	Sleep(u64),
	Exit(i32),
	ProcessFile(String),
	Background(String),
}

/// A line that the agent reads. Only its type matters.
#[derive(Deserialize)]
struct Input {
	#[serde(rename = "type")]
	kind: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let mut script_path = None;
	let mut resumed = None;
	let mut arguments = env::args().skip(1);

	while let Some(argument) = arguments.next() {
		match argument.as_str() {
			"--script" => script_path = arguments.next(),
			"--resume" => resumed = arguments.next(),
			other => return Err(format!("unknown argument {other}").into()),
		}
	}

	let script_path = script_path.ok_or("the agent needs --script <file>")?;
	let script: BTreeMap<String, Vec<Step>> = serde_json::from_str(&fs::read_to_string(script_path)?)?;

	for line in io::stdin().lock().lines() {
		let line = line?;

		let Ok(input) = serde_json::from_str::<Input>(&line) else {
			continue;
		};

		if input.kind == "start"
			&& let Some(identifier) = &resumed
		{
			print(&json!({ "type": "resumed", "identifier": identifier }).to_string())?;
		}

		for step in script.get(&input.kind).into_iter().flatten() {
			take(step, &line)?;
		}
	}

	return Ok(());
}

/// Takes `step` for the line `input` that the agent read.
fn take(step: &Step, input: &str) -> Result<(), Box<dyn std::error::Error>> {
	match step {
		Step::Print(text) => print(text)?,
		Step::Echo => print(&json!({ "type": "text", "text": input }).to_string())?,
		Step::Keep(path) => {
			let mut file = OpenOptions::new().create(true).append(true).open(path)?;
			writeln!(file, "{input}")?;
		}
		Step::StandardError(text) => {
			let mut standard_error = io::stderr().lock();
			writeln!(standard_error, "{text}")?;
			standard_error.flush()?;
		}
		Step::Sleep(milliseconds) => thread::sleep(Duration::from_millis(*milliseconds)),
		Step::Exit(code) => process::exit(*code),
		Step::ProcessFile(path) => fs::write(path, process::id().to_string())?,
		Step::Background(path) => {
			let child = Command::new("sleep")
				.arg("60")
				.stdin(Stdio::null())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.spawn()?;

			fs::write(path, child.id().to_string())?;
		}
	}

	return Ok(());
}

fn print(text: &str) -> io::Result<()> {
	let mut standard_output = io::stdout().lock();
	writeln!(standard_output, "{text}")?;

	return standard_output.flush();
}
