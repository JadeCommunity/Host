//! The programs that run beside a plugin (T-0241), started by a plugin in
//! JavaScript.

use super::support::Plugins;
use super::support::loaded;
use super::support::runner_component;
use super::support::server_manifest;
use super::support::within;
use crate::configuration::EnvironmentChanges;
use crate::environment::CaptureOptions;
use crate::environment::HostEnvironment;
use crate::plugin::CallError;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginLog;
use crate::plugin::PluginOptions;
use crate::test_support::background_process;
use crate::test_support::start_background_process;
use crate::test_support::wait_until_gone;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;
use tokio::time::sleep;

const DECLARED: &str =
	"interfaces = [\"background-programs\"]\nprograms = [\"git\", \"env\", \"jade-no-such-program\"]";

/// A plugin whose detection does what the name of the agent says, as JSON: the
/// name of one of its functions, and the arguments.
const SOURCE: &str = "
	import { find, run } from 'jade:host/programs';
	import { read, release, start } from 'jade:host/background-programs';

	const attempt = (action) => { try { return action(); } catch (error) { return error.payload ?? String(error); } };
	const limits = { timeoutMilliseconds: 60_000, outputBytes: 1024 * 1024 };
	const early = attempt(() => start('sh', [], '/', limits));
	const ended = [];
	let next;

	const functions = {
		start: (name, words, folder, changes) => attempt(() => start(name, words, folder, { ...limits, ...changes })),
		startNext: (words, folder) => { next = [words, folder]; },
		ended: () => ended,
		read: (program, offset, length) => {
			const part = read(program, offset, length);
			return part && { length: part.length, text: new TextDecoder().decode(part.subarray(0, 16)) };
		},
		release,
		early: () => early,
		beside: () => [find('sh') ?? null, attempt(() => run('sh', [], limits))],
		loop: () => { while (true); },
	};

	export const agents = { detect: (request) => {
		const [name, ...words] = JSON.parse(request);
		const version = JSON.stringify(functions[name](...words) ?? null);
		return { version, signIn: { tag: 'unknown' }, support: { tag: 'supported' } };
	} };

	export const programEvents = { onEnded: (program) => {
		ended.push(program);
		if (next) {
			const [words, folder] = next;
			next = undefined;
			start('sh', words, folder, limits);
			throw new Error('after the next one');
		}
	} };
";

/// The most that a test waits for an event, and the pause between two looks.
const LIMIT: Duration = Duration::from_secs(50);
const PAUSE: Duration = Duration::from_millis(10);

/// A host whose plugins may start programs in `folder`.
pub struct Background {
	pub folder: PathBuf,
	pub host: PluginHost,
	plugins: Plugins,
	_directory: tempfile::TempDir,
}

impl Background {
	pub fn new() -> Self {
		return Self::with(DECLARED, &["server"], &[], PluginLimits::default());
	}

	/// The plugins `identifiers`, with `declared` in their manifests. The host has
	/// the `variables` beside its PATH.
	pub fn with(declared: &str, identifiers: &[&str], variables: &[(&str, &str)], limits: PluginLimits) -> Self {
		let directory = tempfile::tempdir().expect("a temporary folder");
		let folder = directory.path().canonicalize().expect("the folder").join("project");
		fs::create_dir(&folder).expect("the project");

		let plugins = Plugins::new();

		for identifier in identifiers {
			plugins.add_server(identifier, &server_manifest(identifier, declared), SOURCE);
		}

		let known = folder.clone();
		let log = PluginLog::open(&plugins.path().join(crate::plugin::PLUGIN_LOG_FILE_NAME)).expect("the log opens");
		let options = PluginOptions::new(limits, environment(variables))
			.with_runner(runner_component())
			.with_log(log)
			.with_program_folders(move || return vec![known.clone()]);

		let host = PluginHost::load_with_defaults(&[], Some(plugins.path()), options).expect("the host loads");

		assert!(host.failures().is_empty(), "{:?}", host.failures());

		return Self { folder, host, plugins, _directory: directory };
	}

	pub async fn try_ask(&self, plugin: &str, request: &Value) -> Result<Value, CallError> {
		let status = within(loaded(&self.host, plugin).detect(&request.to_string())).await?;

		return Ok(serde_json::from_str(&status.version.expect("an answer")).expect("JSON"));
	}

	pub async fn ask(&self, request: Value) -> Value {
		return self.try_ask("server", &request).await.expect("the call works");
	}

	/// Starts a program and returns its number.
	pub async fn start(&self, name: &str, arguments: &[&str], changes: Value) -> u64 {
		let started = self.ask(json!(["start", name, arguments, self.folder, changes])).await;

		return started.as_u64().unwrap_or_else(|| panic!("{started}"));
	}

	pub async fn start_script(&self, script: &str) -> u64 {
		return self.start("sh", &["-c", script], json!({})).await;
	}

	/// What the plugin heard of the end of `program`, once it did.
	pub async fn ended(&self, program: u64) -> Value {
		let started = Instant::now();

		loop {
			let ended = self.ask(json!(["ended"])).await;
			let mut ended = ended.as_array().expect("a list").iter();

			if let Some(ended) = ended.find(|ended| return ended["program"] == program) {
				return ended.clone();
			}

			assert!(started.elapsed() < LIMIT, "the program {program} does not end");
			sleep(PAUSE).await;
		}
	}

	/// The beginning of the output of a program that ended with the code 0.
	pub async fn output(&self, program: u64) -> String {
		let ended = self.ended(program).await;

		assert_eq!(ended["outcome"], json!({ "tag": "exited", "val": 0 }), "{ended}");

		return self.ask(json!(["read", program, 0, 1024])).await["text"]
			.as_str()
			.expect("an output")
			.to_owned();
	}

	pub fn file(&self, name: &str) -> PathBuf {
		return self.folder.join(name);
	}
}

fn environment(variables: &[(&str, &str)]) -> HostEnvironment {
	let mut service: BTreeMap<String, String> = variables
		.iter()
		.map(|(name, value)| return ((*name).to_owned(), (*value).to_owned()))
		.collect();

	service.insert("PATH".to_owned(), std::env::var("PATH").expect("a PATH"));

	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);
}

/// Waits until `holds` does.
async fn until(what: &str, holds: impl Fn() -> bool) {
	let started = Instant::now();

	while !holds() {
		assert!(started.elapsed() < LIMIT, "{what}");
		sleep(PAUSE).await;
	}
}

/// How many files in `folder` begin with `name`.
fn count(folder: &Path, name: &str) -> usize {
	return fs::read_dir(folder)
		.expect("the folder")
		.filter_map(Result::ok)
		.filter(|entry| return entry.file_name().to_string_lossy().starts_with(name))
		.count();
}

/// A script that says that it runs, and goes on once the file `go` is there.
const WAITS: &str = "touch running-$$; while [ ! -e go ]; do sleep 0.02; done; echo went";

#[tokio::test]
async fn plugin_answers_while_a_slow_program_runs_and_hears_of_its_end() {
	let background = Background::new();
	let program = background.start_script(WAITS).await;

	until("the program runs", || return count(&background.folder, "running-") == 1).await;

	assert_eq!(background.ask(json!(["ended"])).await, json!([]));
	assert_eq!(background.ask(json!(["read", program, 0, 10])).await, Value::Null);

	fs::write(background.file("go"), "").expect("the file");

	assert_eq!(
		background.ended(program).await,
		json!({
			"program": program, "outcome": { "tag": "exited", "val": 0 }, "outputBytes": 5, "standardError": "",
		})
	);
	assert_eq!(background.ask(json!(["read", program, 0, 10])).await["text"], "went\n");
	assert_eq!(background.host.plugin("server").expect("the plugin").instantiation_count(), 1);
}

#[tokio::test]
async fn large_output_stays_in_the_host_and_comes_in_parts() {
	const BYTES: u64 = 5_000_000;
	const PART: u64 = 1024 * 1024;

	let background = Background::new();
	let script = format!("yes 1234567 | head -c {BYTES}");
	let program = background.start("sh", &["-c", &script], json!({ "outputBytes": BYTES })).await;

	assert_eq!(background.ended(program).await["outputBytes"], BYTES);

	let mut offset = 0;

	while offset < BYTES {
		let part = background.ask(json!(["read", program, offset, u32::MAX])).await;
		let length = part["length"].as_u64().expect("a length");

		assert_eq!(length, PART.min(BYTES - offset));
		assert_eq!(part["text"].as_str().map(str::len), Some(16));
		offset += length;
	}

	assert_eq!(background.ask(json!(["read", program, 8, 4])).await, json!({ "length": 4, "text": "1234" }));
	assert_eq!(background.ask(json!(["read", program, BYTES, 1])).await["length"], 0);

	background.ask(json!(["release", program])).await;

	assert_eq!(background.ask(json!(["read", program, 0, 1])).await, Value::Null);
}

#[tokio::test]
async fn program_that_writes_100_megabytes_ends_at_the_limit_of_the_host() {
	let background = Background::new();
	let program = background
		.start("sh", &["-c", "head -c 100000000 /dev/zero"], json!({ "outputBytes": u32::MAX }))
		.await;

	let ended = background.ended(program).await;

	assert_eq!((&ended["outcome"], &ended["outputBytes"]), (&json!({ "tag": "output-too-large" }), &json!(0)));
	assert_eq!(background.ask(json!(["read", program, 0, 1])).await, Value::Null);
}

#[tokio::test]
async fn outputs_that_the_plugin_does_not_release_leave_no_room() {
	let background = Background::new();
	let script = ["-c", "head -c 16777216 /dev/zero"];
	let changes = json!({ "outputBytes": 16_777_216 });
	let mut programs = Vec::new();

	for _ in 0..4 {
		let program = background.start("sh", &script, changes.clone()).await;

		assert_eq!(background.ended(program).await["outputBytes"], 16_777_216);
		programs.push(program);
	}

	let refused = background.start("sh", &script, changes.clone()).await;

	assert_eq!(background.ended(refused).await["outcome"]["tag"], "output-too-large");

	background.ask(json!(["release", programs[0]])).await;

	let kept = background.start("sh", &script, changes).await;

	assert_eq!(background.ended(kept).await["outcome"]["tag"], "exited");
}

#[tokio::test]
async fn program_that_fails_says_how() {
	let background = Background::new();
	let failed = background.start_script("echo why >&2; exit 3").await;
	let killed = background.start_script("kill -9 $$").await;
	let loud = background.start_script("head -c 100000 /dev/zero | tr '\\0' x >&2").await;

	let ended = background.ended(failed).await;

	assert_eq!((&ended["outcome"], &ended["standardError"]), (&json!({ "tag": "exited", "val": 3 }), &json!("why\n")));
	assert_eq!(background.ended(killed).await["outcome"], json!({ "tag": "signaled" }));

	let error = background.ended(loud).await["standardError"]
		.as_str()
		.expect("a text")
		.to_owned();

	assert!(error.len() < 17_000 && error.ends_with("x [...]"), "{} bytes", error.len());
}

#[tokio::test]
async fn program_that_never_ends_ends_at_its_limit_with_its_children() {
	let background = Background::new();
	let file = background.file("child");
	let script = format!("{}; wait", start_background_process(&file));
	let program = background
		.start("sh", &["-c", &script], json!({ "timeoutMilliseconds": 5000 }))
		.await;

	assert_eq!(background.ended(program).await["outcome"], json!({ "tag": "timed-out" }));
	wait_until_gone(background_process(&file)).await;
}

#[tokio::test]
async fn child_that_a_program_leaves_behind_ends_with_it() {
	let background = Background::new();
	let file = background.file("child");
	let script = format!("sleep 60 > /dev/null 2>&1 & echo $! > '{}'", file.display());
	let program = background.start_script(&script).await;

	assert_eq!(background.ended(program).await["outcome"], json!({ "tag": "exited", "val": 0 }));
	wait_until_gone(background_process(&file)).await;
}

/// Starts a program with a child, and returns the child once it runs.
async fn start_with_child(background: &Background) -> (u64, rustix::process::Pid) {
	let file = background.file("child");
	let program = background
		.start_script(&format!("{}; wait", start_background_process(&file)))
		.await;

	until("the child runs", || return fs::read_to_string(&file).is_ok_and(|text| return text.ends_with('\n'))).await;

	return (program, background_process(&file));
}

#[tokio::test]
async fn program_ends_when_its_plugin_is_unloaded() {
	let background = Background::new();
	let (_, child) = start_with_child(&background).await;
	let plugin = loaded(&background.host, "server");

	// This is what turning the plugin off does.
	within(plugin.unload()).await;
	wait_until_gone(child).await;

	assert!(!plugin.has_instance().await, "no event brings an instance back");
	assert_eq!(background.ask(json!(["ended"])).await, json!([]));
}

#[tokio::test]
async fn program_ends_when_its_instance_is_lost() {
	let limits = PluginLimits { call_duration: Duration::from_secs(2), ..PluginLimits::default() };
	let background = Background::with(DECLARED, &["server"], &[], limits);
	let (_, child) = start_with_child(&background).await;

	let error = background.try_ask("server", &json!(["loop"])).await;

	assert!(matches!(error, Err(CallError::TimeLimit { .. })), "{error:?}");
	wait_until_gone(child).await;
}

#[test]
fn program_ends_with_the_host() {
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.build()
		.expect("a runtime");

	let background = Background::new();
	let (_, child) = runtime.block_on(start_with_child(&background));

	// The host ends like this: its runtime goes while everything else is still there.
	drop(runtime);
	crate::test_support::assert_gone(child);
}

#[tokio::test]
async fn program_that_is_released_ends_without_an_event() {
	let background = Background::new();
	let (program, child) = start_with_child(&background).await;

	background.ask(json!(["release", program])).await;
	wait_until_gone(child).await;

	let next = background.start_script("true").await;

	background.ended(next).await;
	assert_eq!(background.ask(json!(["ended"])).await.as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn four_programs_of_a_plugin_run_at_once_and_the_others_wait() {
	let background = Background::new();
	let mut programs = Vec::new();

	for _ in 0..6 {
		programs.push(background.start_script(WAITS).await);
	}

	let running = || return count(&background.folder, "running-");

	until("four programs run", || return running() == 4).await;
	sleep(Duration::from_millis(200)).await;
	assert_eq!(running(), 4);

	fs::write(background.file("go"), "").expect("the file");

	for program in programs {
		assert_eq!(background.output(program).await, "went\n");
	}

	assert_eq!(running(), 6);
}

#[tokio::test]
async fn eight_programs_of_all_plugins_run_at_once() {
	let plugins = ["one", "two", "three"];
	let background = Background::with(DECLARED, &plugins, &[], PluginLimits::default());

	for plugin in plugins {
		for _ in 0..4 {
			let request = json!(["start", "sh", ["-c", WAITS], background.folder, {}]);
			let started = background.try_ask(plugin, &request).await.expect("the call works");

			assert!(started.is_u64(), "{started}");
		}
	}

	let running = || return count(&background.folder, "running-");

	until("eight programs run", || return running() == 8).await;
	sleep(Duration::from_millis(200)).await;
	assert_eq!(running(), 8);

	fs::write(background.file("go"), "").expect("the file");
	until("the others run", || return running() == 12).await;
}

#[tokio::test]
async fn plugin_cannot_start_programs_without_an_end() {
	let background = Background::new();

	for _ in 0..64 {
		background.start_script("sleep 60").await;
	}

	let refused = background
		.ask(json!(["start", "sh", ["-c", "true"], background.folder, {}]))
		.await;

	assert_eq!(refused, "too-many-programs");
}

#[tokio::test]
async fn program_that_the_plugin_does_not_reach_is_refused_at_once() {
	let background = Background::new();
	let start = |name: &str| return json!(["start", name, [], background.folder, {}]);

	assert_eq!(background.ask(start("ls")).await, "not-declared");
	assert_eq!(background.ask(start("/bin/sh")).await, "not-declared");
	assert_eq!(background.ask(start("jade-no-such-program")).await, "not-found");
	assert_eq!(background.ask(json!(["early"])).await, "not-declared", "no program starts while the code loads");
}

#[tokio::test]
async fn each_interface_reaches_only_what_the_manifest_declares() {
	let background = Background::new();

	assert_eq!(background.ask(json!(["beside"])).await, json!([null, "not-declared"]));

	let programs = "interfaces = [\"programs\"]";
	let only_programs = Background::with(programs, &["server"], &[], PluginLimits::default());
	let started = only_programs.ask(json!(["start", "sh", [], only_programs.folder, {}])).await;

	assert_eq!(started, "not-declared");
	assert!(only_programs.ask(json!(["beside"])).await[0].is_string());
}

#[tokio::test]
async fn folder_that_is_not_allowed_is_an_event_and_starts_nothing() {
	let background = Background::new();
	let outside = background.folder.parent().expect("a parent").join("outside");
	let (link, back) = (background.file("link"), background.folder.join("../outside"));

	fs::create_dir(&outside).expect("a folder");
	std::os::unix::fs::symlink(&outside, &link).expect("a link");

	for folder in [outside.as_path(), &link, &back, &background.file("missing"), Path::new("project")] {
		let started = background
			.ask(json!(["start", "sh", ["-c", "touch ran; pwd"], folder, {}]))
			.await;

		let ended = background.ended(started.as_u64().expect("a number")).await;

		assert_eq!(ended["outcome"], json!({ "tag": "folder-refused" }), "{}", folder.display());
	}

	assert!(!outside.join("ran").exists());
}

#[tokio::test]
async fn program_runs_in_the_folder_behind_a_link() {
	let background = Background::new();
	let inside = background.file("inside");
	let link = background.folder.parent().expect("a parent").join("link");

	fs::create_dir(&inside).expect("a folder");
	std::os::unix::fs::symlink(&inside, &link).expect("a link");

	let request = json!(["start", "sh", ["-c", "touch here"], link, {}]);
	let program = background.ask(request).await.as_u64().expect("a number");

	assert_eq!(background.ended(program).await["outcome"], json!({ "tag": "exited", "val": 0 }));
	assert!(inside.join("here").exists());
}

#[tokio::test]
async fn program_gets_the_variables_of_git_and_no_other() {
	let variables = [("HOME", "/home/person"), ("XDG_CONFIG_HOME", "/configuration"), ("GH_TOKEN", "secret")];
	let background = Background::with(DECLARED, &["server"], &variables, PluginLimits::default());

	// The output is longer than what the plugin shows of it, so the program writes it to a file.
	let program = background.start_script("env > variables").await;

	background.ended(program).await;

	let found = fs::read_to_string(background.file("variables")).expect("the variables");
	let mut names: Vec<&str> = found
		.lines()
		.filter_map(|line| return line.split_once('=').map(|(name, _)| return name))
		// The shell sets these by itself.
		.filter(|name| return !["PWD", "OLDPWD", "SHLVL", "_"].contains(name))
		.collect();

	names.sort_unstable();

	assert_eq!(
		names,
		[
			"GIT_ASKPASS",
			"GIT_CONFIG_COUNT",
			"GIT_CONFIG_KEY_0",
			"GIT_CONFIG_KEY_1",
			"GIT_CONFIG_VALUE_0",
			"GIT_CONFIG_VALUE_1",
			"GIT_EDITOR",
			"GIT_OPTIONAL_LOCKS",
			"GIT_SEQUENCE_EDITOR",
			"GIT_SSH_COMMAND",
			"GIT_TERMINAL_PROMPT",
			"HOME",
			"PATH",
			"XDG_CONFIG_HOME",
		]
	);
}

#[tokio::test]
async fn plugin_starts_the_next_program_when_one_ends_also_when_it_then_throws() {
	let background = Background::new();

	background
		.ask(json!(["startNext", ["-c", "echo next"], background.folder]))
		.await;

	let first = background.start_script("true").await;

	background.ended(first).await;
	assert_eq!(background.output(first + 1).await, "next\n");
	assert!(
		background
			.plugins
			.log()
			.contains("program-events.on-ended failed: Error: after the next one"),
		"{}",
		background.plugins.log()
	);
}

#[tokio::test]
async fn server_without_the_events_does_not_start() {
	let plugins = Plugins::new();
	let source = SOURCE.replace("export const programEvents", "const programEvents");
	plugins.add_server("server", &server_manifest("server", DECLARED), &source);
	let host = plugins.load_servers(PluginLimits::default());

	let error = within(loaded(&host, "server").detect("[]"))
		.await
		.expect_err("the events are missing");

	assert!(error.to_string().contains("server.js must export \"programEvents\""), "{error}");
}
