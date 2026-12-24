//! `jade serve`, `jade status`, `jade stop` and `jade restart`, run as the
//! real binary on a state directory of their own.

use jade_client::Client;
use jade_client::ClientConfiguration;
use jade_client::ConnectionState;
use jade_client::LiveSession;
use jade_client::SessionStatus;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::UnixSocketListener;
use jade_host::state::HostLock;
use jade_host::state::LOCK_FILE_NAME;
use jade_host::state::StateDirectory;
use jade_protocol::AgentIdentifier;
use jade_protocol::ContentBlock;
use jade_protocol::HostSessions;
use jade_protocol::HostStatusResult;
use jade_protocol::MAXIMUM_PAYLOAD_LENGTH;
use jade_protocol::PromptContent;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::TranscriptEntry;
use jade_protocol::Turn;
use jade_protocol::TurnState;
use jade_protocol::method::ProjectAdd;
use jade_protocol::method::ProjectAddParameters;
use jade_protocol::method::SessionCreate;
use jade_protocol::method::SessionCreateParameters;
use jade_protocol::method::SessionPrompt;
use jade_protocol::method::SessionPromptParameters;
use rustix::process::Pid;
use rustix::process::getpgid;
use rustix::process::test_kill_process;
use std::fs;
use std::fs::File;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream as BlockingUnixStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Output;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use support::LIMIT;
use support::RunningHost;
use support::Sandbox;
use support::run_within_limit;
use support::text;
use tokio::net::UnixStream;
use tokio::runtime::Runtime;
use tokio::time::timeout;

mod support;

fn send_terminate_signal(host: &RunningHost) {
	let status = Command::new("kill")
		.arg("-TERM")
		.arg(host.child.id().to_string())
		.status()
		.expect("kill runs");

	assert!(status.success(), "kill failed");
}

/// Runs `jade stop` when the test ends, also when it fails, for the host that
/// `jade restart` started in the background.
struct StopAtEnd<'a>(&'a Sandbox);

impl Drop for StopAtEnd<'_> {
	fn drop(&mut self) {
		// Without a host, `jade stop` fails, which changes nothing here.
		let _ = self.0.command("stop").arg("--force").output();
	}
}

/// Runs `jade stop` or `jade restart` so that it ends the work of the sessions
/// too.
fn run_with_force(sandbox: &Sandbox, subcommand: &str) -> Output {
	let mut command = sandbox.command(subcommand);
	command.arg("--force");

	return run_within_limit(command);
}

/// Writes the configuration file that the hosts of the sandbox read.
fn write_configuration(sandbox: &Sandbox, text: &str) {
	let configuration = sandbox.directory.path().join("configuration/jade");

	fs::create_dir_all(&configuration).expect("the configuration folder");
	fs::write(configuration.join("config.toml"), text).expect("the configuration file");
}

/// Leaves a socket file in the state directory that nothing listens on, as a
/// host that crashed does, and waits until a connection to it is refused.
///
/// A child that another test spawns while the listener is open holds a copy
/// of it until it runs its program, so the listener can outlive its drop
/// (T-0065). The thread below plays that child on every run. It keeps the
/// listener until a connection closes without sending anything, as the wait
/// does, and drops the connections of `jade status`.
fn leave_a_socket_behind(sandbox: &Sandbox) {
	fs::create_dir_all(sandbox.state()).expect("the state directory");

	let listener = UnixListener::bind(sandbox.socket()).expect("a socket file");

	thread::spawn(move || {
		for connection in listener.incoming() {
			let Ok(mut connection) = connection else {
				return;
			};

			if matches!(connection.read(&mut [0]), Ok(0)) {
				return;
			}
		}
	});

	let deadline = Instant::now() + LIMIT;

	while BlockingUnixStream::connect(sandbox.socket()).is_ok() {
		assert!(
			Instant::now() < deadline,
			"something still listens on {} {LIMIT:?} after the test dropped its listener",
			sandbox.socket().display()
		);

		thread::sleep(Duration::from_millis(50));
	}

	assert!(sandbox.socket().exists(), "the socket file was not left behind");
}

/// The process that listens on a socket.
fn host_process(socket: &Path) -> Pid {
	let runtime = Runtime::new().expect("a Tokio runtime");

	return runtime.block_on(async {
		let connection = UnixStream::connect(socket).await.expect("a host listens");
		let credentials = connection.peer_cred().expect("the credentials of the host");

		return credentials.pid().and_then(Pid::from_raw).expect("the process of the host");
	});
}

/// Puts a fake `pi` first on the `PATH` of the agents that the hosts of the
/// sandbox start, through the configuration file, and returns the file in
/// which the agent writes its process identifier.
///
/// It prints a version that the Pi plugin supports. As an agent it never
/// answers, so a turn runs until something ends it, and it ignores the end of
/// its input, so only a signal ends it.
fn install_fake_pi(sandbox: &Sandbox) -> PathBuf {
	let programs = sandbox.directory.path().join("programs");
	let process_file = sandbox.directory.path().join("agent.process");

	fs::create_dir_all(&programs).expect("the folder of the programs");

	let program = programs.join("pi");
	let script = format!(
		"#!/bin/sh\ncase \"$1\" in\n--version) echo 1.8.0 ;;\n*) echo $$ > '{}'; exec sleep 600 ;;\nesac\n",
		process_file.display()
	);

	fs::write(&program, script).expect("the fake pi");
	fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the fake pi can run");

	let path = format!("{}:/usr/bin:/bin", programs.display());

	write_configuration(sandbox, &format!("[environment.replace]\nPATH = \"{path}\"\n"));

	return process_file;
}

/// The process identifier that the fake `pi` wrote to `file`, once it wrote it.
fn agent_process(file: &Path) -> Pid {
	let deadline = Instant::now() + LIMIT;

	loop {
		let process = fs::read_to_string(file)
			.ok()
			.and_then(|text| return text.trim().parse().ok())
			.and_then(Pid::from_raw);

		if let Some(process) = process {
			return process;
		}

		assert!(Instant::now() < deadline, "no agent wrote its process identifier within {LIMIT:?}");
		thread::sleep(Duration::from_millis(20));
	}
}

fn assert_gone(process: Pid) {
	let deadline = Instant::now() + LIMIT;

	while test_kill_process(process).is_ok() {
		assert!(Instant::now() < deadline, "the agent (process {process}) still runs");
		thread::sleep(Duration::from_millis(20));
	}
}

/// Adds a project, creates a session of the fake `pi` in it and sends it a
/// prompt, so that a turn runs.
async fn start_a_turn(client: &Client, folder: &Path) -> SessionIdentifier {
	let folder = folder.to_str().expect("a path in UTF-8").to_owned();

	let project = client
		.request::<ProjectAdd>(&ProjectAddParameters { folder, name: None })
		.await
		.expect("the project is added");

	let session = client
		.request::<SessionCreate>(&SessionCreateParameters {
			project: Some(project.identifier),
			agent: AgentIdentifier::new("pi"),
			model: None,
			mode: None,
		})
		.await
		.expect("the session is created");

	let prompt = vec![PromptContent::Text(TextContent::new("Work"))];

	client
		.request::<SessionPrompt>(&SessionPromptParameters { session: session.identifier.clone(), prompt })
		.await
		.expect("the prompt is sent");

	return session.identifier;
}

/// The turn of a session, from the snapshot that the host sends.
async fn turn_of(client: &Client, session: SessionIdentifier) -> Turn {
	let live = LiveSession::start(client, session);
	let mut changes = live.watch();

	loop {
		{
			let reading = changes.borrow_and_update();

			if let SessionStatus::Failed(error) = &reading.status {
				panic!("the session cannot be followed: {error}");
			}

			if let (SessionStatus::Ready, Some(state)) = (&reading.status, &reading.state) {
				return state.turn.clone();
			}
		}

		changes.changed().await.expect("the session is followed");
	}
}

/// What the sessions of the host do, as `jade status --json` says it.
fn sessions_of(sandbox: &Sandbox) -> Option<HostSessions> {
	let mut command = sandbox.command("status");
	command.arg("--json");

	let output = run_within_limit(command);

	assert!(output.status.success(), "{}", text(&output.stderr));

	let status: HostStatusResult = serde_json::from_slice(&output.stdout).expect("the status is JSON");

	return status.sessions;
}

fn wait_for_exit(host: &mut RunningHost) -> ExitStatus {
	let deadline = Instant::now() + LIMIT;

	loop {
		if let Some(status) = host.child.try_wait().expect("the host can be waited for") {
			return status;
		}

		assert!(Instant::now() < deadline, "the host did not exit within {LIMIT:?}");
		thread::sleep(Duration::from_millis(50));
	}
}

#[test]
fn command_line_second_host_on_the_same_state_directory() {
	let sandbox = Sandbox::new();
	let _host = sandbox.start_host();

	let output = sandbox.run("serve");

	assert!(!output.status.success(), "the second host ran");

	let message = text(&output.stderr);

	assert!(message.contains("already running"), "{message}");
	assert!(message.contains(&sandbox.socket().display().to_string()), "{message}");
}

#[test]
fn command_line_hosts_started_together_leave_exactly_one_running() {
	const ROUNDS: usize = 5;

	for _ in 0..ROUNDS {
		let sandbox = Sandbox::new();

		let mut hosts: Vec<RunningHost> = (0..2)
			.map(|_| return RunningHost { child: sandbox.command("serve").spawn().expect("jade serve starts") })
			.collect();

		// The loser exits at once, and the winner serves until it gets a signal.
		let deadline = Instant::now() + LIMIT;

		let loser = loop {
			let exited = hosts.iter_mut().position(|host| {
				return host.child.try_wait().expect("the host can be waited for").is_some();
			});

			if let Some(index) = exited {
				break hosts.remove(index);
			}

			assert!(Instant::now() < deadline, "no host exited within {LIMIT:?}");
			thread::sleep(Duration::from_millis(20));
		};

		let mut loser = loser;
		let status = loser.child.wait().expect("the host can be waited for");
		let mut stderr = Vec::new();

		loser
			.child
			.stderr
			.take()
			.expect("the standard error is piped")
			.read_to_end(&mut stderr)
			.expect("the standard error of the host");

		let message = text(&stderr);

		assert!(!status.success(), "a host exited without an error: {message}");
		assert!(message.contains("already running"), "{message}");

		let [mut winner] = <[RunningHost; 1]>::try_from(hosts).unwrap_or_else(|_| panic!("one host is left"));

		let status = sandbox.run("status");

		assert!(status.status.success(), "{}", text(&status.stderr));
		assert!(winner.child.try_wait().expect("the host can be waited for").is_none(), "the winner ended");
		assert!(sandbox.socket().exists(), "the winner has no socket");
	}
}

#[test]
fn command_line_socket_left_behind() {
	let sandbox = Sandbox::new();

	leave_a_socket_behind(&sandbox);

	let _host = sandbox.start_host();
	let output = sandbox.run("status");

	assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn command_line_status_of_a_running_host() {
	let sandbox = Sandbox::new();
	let _host = sandbox.start_host();

	let output = sandbox.run("status");
	let report = text(&output.stdout);

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(report.contains(concat!("Version: ", env!("CARGO_PKG_VERSION"))), "{report}");
	assert!(report.contains(&format!("State directory: {}", sandbox.state().display())), "{report}");
	assert!(report.contains(&format!("Socket: {}", sandbox.socket().display())), "{report}");
	assert!(report.contains("Environment:"), "{report}");
	assert!(report.contains("  claude-code 0.1.0"), "{report}");
}

/// A debug host compiles the default plugins before it listens. Without
/// optimized wasmtime and Cranelift in the dev profile, it took 13 seconds
/// (T-0052). It takes about one second now, so this limit leaves room for a
/// slow CI runner and fails when the optimization is lost.
///
/// Other builds on the machine slow one start down for reasons that are not
/// the host's, so the test passes when any of a few starts is quick. Losing the
/// optimization makes every start slow, so it still fails then.
#[test]
fn command_line_host_with_the_default_plugins_answers_status_quickly() {
	const START_LIMIT: Duration = Duration::from_secs(10);
	const ATTEMPTS: usize = 3;

	let mut elapsed_times = Vec::with_capacity(ATTEMPTS);

	for _ in 0..ATTEMPTS {
		let sandbox = Sandbox::new();
		let started = Instant::now();
		let _host = sandbox.start_host();
		let elapsed = started.elapsed();

		if elapsed < START_LIMIT {
			return;
		}

		elapsed_times.push(elapsed);
	}

	panic!("the host answered status after {elapsed_times:?} in {ATTEMPTS} starts, the limit is {START_LIMIT:?}");
}

#[test]
fn command_line_status_waits_for_a_host_that_is_starting() {
	let sandbox = Sandbox::new();
	let lock = HostLock::acquire(&sandbox.state()).expect("the lock of the state directory");

	let mut command = sandbox.command("status");
	let mut child = command.spawn().expect("jade status starts");
	let mut stderr = BufReader::new(child.stderr.take().expect("the standard error is piped"));
	let mut line = String::new();

	stderr.read_line(&mut line).expect("the first line of the standard error");

	assert!(line.contains("is starting"), "status did not say that it waits for the host: {line:?}");
	assert!(child.try_wait().expect("status can be waited for").is_none(), "status ended while the host started");

	// The host ends without a socket. Status stops waiting and says that no host runs.
	drop(lock);

	let deadline = Instant::now() + LIMIT;

	let status = loop {
		if let Some(status) = child.try_wait().expect("status can be waited for") {
			break status;
		}

		if Instant::now() > deadline {
			child.kill().expect("stopping status");
			panic!("status kept waiting within {LIMIT:?} after the lock was released");
		}

		thread::sleep(Duration::from_millis(20));
	};

	let mut rest = String::new();

	stderr.read_to_string(&mut rest).expect("the rest of the standard error");

	assert!(!status.success(), "status succeeded without a host");
	assert!(rest.contains("no host runs"), "{rest}");
}

/// `jade status` holds the lock of the state directory for an instant when the
/// host does not answer, to tell a host that is starting from no host. A host
/// that starts in that instant waits for the check to end (T-0069).
///
/// The test holds the lock as a status check does, for longer than a host
/// takes to reach it, because nothing tells when the host has tried it.
#[test]
fn command_line_status_check_during_the_start_of_a_host_lets_it_start() {
	const CHECK_DURATION: Duration = Duration::from_secs(2);

	let sandbox = Sandbox::new();

	// The lock file of a host that ran before, which a status check locks.
	drop(HostLock::acquire(&sandbox.state()).expect("the lock of the state directory"));

	let check = File::open(sandbox.state().join(LOCK_FILE_NAME)).expect("the lock file");

	check.lock_shared().expect("the shared lock of a status check");

	let mut host = sandbox.spawn_host();
	let end_of_check = Instant::now() + CHECK_DURATION;

	// A host that takes the check for another host exits meanwhile.
	while Instant::now() < end_of_check && host.child.try_wait().expect("the host can be waited for").is_none() {
		thread::sleep(Duration::from_millis(20));
	}

	drop(check);

	sandbox.wait_until_answering(&mut host);
}

#[test]
fn command_line_status_without_a_host() {
	let sandbox = Sandbox::new();

	let output = sandbox.run("status");

	assert!(!output.status.success(), "status succeeded without a host");
	assert!(text(&output.stderr).contains("no host runs"), "{}", text(&output.stderr));
}

#[test]
fn command_line_status_as_json_says_what_the_sessions_do() {
	let sandbox = Sandbox::new();

	assert_eq!(sandbox.run("status").status.code(), Some(3), "a script tells no host from a failure");

	let _host = sandbox.start_host();

	let sessions = HostSessions { working: 0, waiting_for_person: 0, starting: 0 };

	assert_eq!(sessions_of(&sandbox), Some(sessions));
}

#[test]
fn command_line_status_with_a_socket_nobody_listens_on() {
	let sandbox = Sandbox::new();

	leave_a_socket_behind(&sandbox);

	let output = sandbox.run("status");

	assert!(!output.status.success(), "status succeeded without a host");
	assert!(text(&output.stderr).contains("no host runs"), "{}", text(&output.stderr));
}

#[test]
fn command_line_signal_ends_the_host_and_removes_the_socket() {
	let sandbox = Sandbox::new();
	let mut host = sandbox.start_host();

	assert!(sandbox.socket().exists());

	send_terminate_signal(&host);

	assert!(wait_for_exit(&mut host).success(), "the host exited with an error");
	assert!(!sandbox.socket().exists(), "the socket file is still there");
}

#[test]
fn command_line_stop_without_a_host() {
	let sandbox = Sandbox::new();

	let output = sandbox.run("stop");

	assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
	assert!(text(&output.stderr).contains("no host runs"), "{}", text(&output.stderr));
}

#[test]
fn command_line_stop_ends_the_host() {
	let sandbox = Sandbox::new();
	let mut host = sandbox.start_host();

	let output = sandbox.run("stop");

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(wait_for_exit(&mut host).success(), "the host exited with an error");
	assert!(!sandbox.socket().exists(), "the socket file is still there");
	assert!(!HostLock::is_held(&sandbox.state()).expect("the lock file can be read"), "the lock is still held");
}

#[test]
fn command_line_stop_during_a_turn_ends_the_agent_and_interrupts_the_session() {
	let sandbox = Sandbox::new();
	let process_file = install_fake_pi(&sandbox);
	let folder = sandbox.directory.path().join("project");
	let runtime = Runtime::new().expect("a Tokio runtime");

	fs::create_dir_all(&folder).expect("the folder of the project");

	let mut host = sandbox.start_host();

	let session = runtime.block_on(async {
		let client = Client::start(ClientConfiguration::in_state_directory(&sandbox.state()));

		let session = timeout(LIMIT, start_a_turn(&client, &folder))
			.await
			.expect("the turn starts in time");

		let turn = timeout(LIMIT, turn_of(&client, session.clone()))
			.await
			.expect("the snapshot comes in time");

		assert_eq!(turn.state, TurnState::Running);

		return session;
	});

	let agent = agent_process(&process_file);
	let output = run_with_force(&sandbox, "stop");

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(wait_for_exit(&mut host).success(), "the host exited with an error");
	assert_gone(agent);

	let _host = sandbox.start_host();

	let turn = runtime.block_on(async {
		let client = Client::start(ClientConfiguration::in_state_directory(&sandbox.state()));

		return timeout(LIMIT, turn_of(&client, session))
			.await
			.expect("the snapshot comes in time");
	});

	assert_eq!(turn, Turn { state: TurnState::Idle, stop_reason: Some(StopReason::HostStopped) });
}

#[test]
fn command_line_stop_and_restart_leave_a_session_that_works() {
	let sandbox = Sandbox::new();
	let _stop = StopAtEnd(&sandbox);
	let process_file = install_fake_pi(&sandbox);
	let folder = sandbox.directory.path().join("project");
	let runtime = Runtime::new().expect("a Tokio runtime");

	fs::create_dir_all(&folder).expect("the folder of the project");

	let mut host = sandbox.start_host();

	runtime.block_on(async {
		let client = Client::start(ClientConfiguration::in_state_directory(&sandbox.state()));

		timeout(LIMIT, start_a_turn(&client, &folder))
			.await
			.expect("the turn starts in time");
	});

	let agent = agent_process(&process_file);
	let working = HostSessions { working: 1, waiting_for_person: 0, starting: 0 };

	assert_eq!(sessions_of(&sandbox), Some(working));

	for subcommand in ["stop", "restart"] {
		let output = sandbox.run(subcommand);
		let message = text(&output.stderr);

		assert_eq!(output.status.code(), Some(4), "{subcommand}: {message}");
		assert!(message.contains("1 session works, so the host goes on"), "{subcommand}: {message}");
		assert!(message.contains(&sandbox.state().display().to_string()), "{subcommand}: {message}");
		assert!(host.child.try_wait().expect("the host can be waited for").is_none(), "{subcommand} ended the host");
		assert!(test_kill_process(agent).is_ok(), "{subcommand} ended the agent");
		assert_eq!(sessions_of(&sandbox), Some(working), "{subcommand} ended the turn");
	}

	let output = run_with_force(&sandbox, "restart");

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(wait_for_exit(&mut host).success(), "the host exited with an error");
	assert_gone(agent);
	assert_eq!(sessions_of(&sandbox), Some(HostSessions::default()));
}

/// A host from before `host/stop` has no such method, as this one, which has
/// none at all.
#[test]
fn command_line_stop_and_restart_leave_a_host_that_does_not_know_whether_a_session_works() {
	let sandbox = Sandbox::new();
	let runtime = Runtime::new().expect("a Tokio runtime");
	let state = StateDirectory::open(sandbox.state()).expect("the state directory");
	let _lock = HostLock::acquire(&sandbox.state()).expect("the lock of the state directory");
	let _runtime_context = runtime.enter();
	let listener = UnixSocketListener::bind_in(&state).expect("the socket");

	let host = runtime.spawn(async move { return Server::new(Router::new()).serve(listener).await });

	for subcommand in ["stop", "restart"] {
		let output = sandbox.run(subcommand);
		let message = text(&output.stderr);

		assert_eq!(output.status.code(), Some(4), "{subcommand}: {message}");
		assert!(message.contains("it is older than this jade"), "{subcommand}: {message}");
		assert!(message.contains("--force"), "{subcommand}: {message}");
	}

	assert!(!host.is_finished(), "the host ended");
}

#[test]
fn command_line_configuration_that_is_not_valid_stops_the_host() {
	let sandbox = Sandbox::new();

	write_configuration(&sandbox, "unknown_key = 1\n");

	let output = sandbox.run("serve");

	assert!(!output.status.success(), "the host ran with a configuration that is not valid");
	assert!(text(&output.stderr).contains("configuration"), "{}", text(&output.stderr));
	assert!(!sandbox.socket().exists());
}

#[test]
fn command_line_restart_replaces_a_running_host() {
	let sandbox = Sandbox::new();
	let _stop = StopAtEnd(&sandbox);
	let mut old = sandbox.start_host();

	let output = sandbox.run("restart");
	let report = text(&output.stdout);

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(report.contains(&format!("Stopped the host (process {})", old.child.id())), "{report}");
	assert!(report.contains(concat!("Version: ", env!("CARGO_PKG_VERSION"))), "{report}");
	assert!(wait_for_exit(&mut old).success(), "the old host exited with an error");

	let status = sandbox.run("status");

	assert!(status.status.success(), "{}", text(&status.stderr));

	let new = host_process(&sandbox.socket());

	assert_ne!(new.as_raw_pid().cast_unsigned(), old.child.id(), "the old host answers");
	assert_eq!(getpgid(Some(new)).expect("the process group of the host"), new, "the host shares a process group");
}

/// A shell of a checkout names the state directory in a variable, and a
/// command there must not touch the host of the default one (D-0146).
#[test]
fn command_line_restart_with_the_variable_replaces_that_host_and_no_other() {
	let sandbox = Sandbox::new();
	let other = Sandbox::new();
	let _stop = StopAtEnd(&sandbox);
	let mut old = sandbox.start_host();
	let mut other_host = other.start_host();

	// The default state directory of this command is the one of the other host.
	let default_parent = other.directory.path().join("default");
	fs::create_dir(&default_parent).expect("the folder of the default state directory");
	symlink(other.state(), default_parent.join("jade")).expect("the default state directory");

	let mut command = Command::new(&sandbox.executable);

	command
		.arg("restart")
		.env("JADE_STATE_DIRECTORY", sandbox.state())
		.env("XDG_STATE_HOME", &default_parent)
		.env("XDG_CONFIG_HOME", sandbox.directory.path().join("configuration"))
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());

	let output = run_within_limit(command);
	let message = text(&output.stderr);
	let named = format!("{} (from JADE_STATE_DIRECTORY)", sandbox.state().display());

	assert!(output.status.success(), "{message}");
	assert!(message.contains(&named), "{message}");
	assert!(wait_for_exit(&mut old).success(), "the old host exited with an error");
	assert!(sandbox.run("status").status.success(), "no host runs for the directory of the variable");
	assert!(other_host.child.try_wait().expect("the host can be waited for").is_none(), "the other host ended");
}

#[test]
fn command_line_restart_without_a_host_starts_one() {
	let sandbox = Sandbox::new();
	let _stop = StopAtEnd(&sandbox);

	let output = sandbox.run("restart");

	assert!(output.status.success(), "{}", text(&output.stderr));
	assert!(!text(&output.stdout).contains("Stopped"), "{}", text(&output.stdout));

	let status = sandbox.run("status");

	assert!(status.status.success(), "{}", text(&status.stderr));
}

#[test]
fn command_line_restart_reports_a_host_that_does_not_start() {
	let sandbox = Sandbox::new();
	let _stop = StopAtEnd(&sandbox);
	let configuration = sandbox.directory.path().join("other.toml");

	fs::write(&configuration, "unknown_key = 1\n").expect("the configuration file");

	let mut command = sandbox.command("restart");

	command.arg("--config").arg(&configuration);

	let output = run_within_limit(command);
	let message = text(&output.stderr);

	assert_eq!(output.status.code(), Some(1), "{message}");
	assert!(message.contains("did not start"), "{message}");
	assert!(message.contains("unknown_key"), "{message}");
	assert!(!sandbox.socket().exists(), "the socket file is there");
}

/// The prompts of the person make a transcript that no frame holds, and a
/// client still gets all of it (T-0151).
#[test]
fn command_line_session_with_a_transcript_longer_than_a_frame_opens() {
	let sandbox = Sandbox::new();
	let folder = sandbox.directory.path().join("project");
	fs::create_dir(&folder).expect("the project folder");
	install_fake_pi(&sandbox);

	let runtime = Runtime::new().expect("a Tokio runtime");
	let configuration = ClientConfiguration::in_state_directory(&sandbox.state());
	let long = "a line of text\n".repeat(MAXIMUM_PAYLOAD_LENGTH / 28);

	let mut host = sandbox.start_host();
	let session = runtime.block_on(async {
		let client = Client::start(configuration.clone());

		return timeout(LIMIT, start_a_turn(&client, &folder))
			.await
			.expect("the turn starts in time");
	});

	// The fake agent never ends a turn, so a new host does before each of the next prompts.
	for _ in 0..3 {
		assert!(run_with_force(&sandbox, "stop").status.success());
		wait_for_exit(&mut host);
		host = sandbox.start_host();

		runtime.block_on(async {
			let client = Client::start(configuration.clone());
			let prompt = vec![PromptContent::Text(TextContent::new(&long))];
			let parameters = SessionPromptParameters { session: session.clone(), prompt };

			timeout(LIMIT, client.request::<SessionPrompt>(&parameters))
				.await
				.expect("the host answers in time")
				.expect("the prompt is sent");
		});
	}

	let transcript = runtime.block_on(async {
		let client = Client::start(configuration.clone());
		let live = LiveSession::start(&client, session.clone());
		let mut changes = live.watch();

		let reading = timeout(LIMIT, changes.wait_for(|reading| return reading.status != SessionStatus::Loading))
			.await
			.expect("the session opens in time")
			.expect("the session is followed")
			.clone();

		assert_eq!(reading.status, SessionStatus::Ready);
		assert_eq!(client.state(), ConnectionState::Connected);

		return reading.state.expect("the state of the session").transcript;
	});

	let long_prompts = transcript
		.iter()
		.filter(|entry| {
			return matches!(
				entry,
				TranscriptEntry::Message(message) if message.content == [ContentBlock::Text(TextContent::new(&long))]
			);
		})
		.count();

	assert_eq!(long_prompts, 3);

	assert!(run_with_force(&sandbox, "stop").status.success());
	wait_for_exit(&mut host);
}
