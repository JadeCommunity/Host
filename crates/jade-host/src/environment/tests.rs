use super::CaptureError;
use super::CaptureOptions;
use super::HostEnvironment;
use crate::configuration::EnvironmentChanges;
use crate::test_support::assert_gone;
use crate::test_support::background_process;
use crate::test_support::executable;
use crate::test_support::retry_while_busy;
use crate::test_support::start_background_process;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use std::time::Instant;

type TestResult = Result<(), Box<dyn Error>>;

const RUN_SCRIPT: &str = "for argument; do script=\"$argument\"; done\neval \"$script\"";

/// A fake login shell that adds `extra` to the front of `PATH`, prints noise
/// like a startup file, then runs the script the host passes as its last
/// argument.
fn fake_shell(folder: &Path, extra: &Path) -> Result<PathBuf, Box<dyn Error>> {
	let body =
		format!("PATH=\"{}:$PATH\"; export PATH\necho 'noise from the startup files'\n{RUN_SCRIPT}", extra.display());

	return Ok(executable(folder, "fake-shell", &body)?);
}

fn service() -> BTreeMap<String, String> {
	return BTreeMap::from([
		("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
		("HOME".to_owned(), "/home/person".to_owned()),
	]);
}

fn options(shell: PathBuf, timeout: Duration) -> CaptureOptions {
	return CaptureOptions { shell: Some(shell), timeout };
}

fn capture(shell: &Path) -> HostEnvironment {
	return capture_changed(shell, &EnvironmentChanges::default());
}

/// Captures from a script that the test wrote, so a failure to start it is
/// retried (see [`executable`]).
fn capture_changed(shell: &Path, changes: &EnvironmentChanges) -> HostEnvironment {
	return retry_while_busy(
		|| {
			return HostEnvironment::capture_with(
				&options(shell.to_path_buf(), Duration::from_secs(10)),
				changes,
				service(),
			);
		},
		|environment| return matches!(environment.fallback(), Some(CaptureError::Spawn { .. })),
	);
}

#[test]
fn agent_only_on_the_shell_path_is_found() -> TestResult {
	let folder = tempfile::tempdir()?;
	let extra = folder.path().join("extra");

	fs::create_dir(&extra)?;
	executable(&extra, "agent", "exit 0")?;

	let environment = capture(&fake_shell(folder.path(), &extra)?);

	assert_eq!(environment.fallback(), None);
	assert_eq!(environment.find_program("agent"), Some(extra.join("agent")));
	assert_eq!(environment.find_program("missing"), None);

	let status = retry_while_busy(
		|| return Command::new("agent").env_clear().envs(environment.variables()).status(),
		|result| return matches!(result, Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy),
	)?;

	assert!(status.success());

	return Ok(());
}

/// What a host that a devenv shell started inherits, and what the login
/// session of the person gives it.
#[test]
fn shell_starts_with_the_login_session_and_not_with_what_the_host_inherited() -> TestResult {
	let folder = tempfile::tempdir()?;
	let shell = executable(folder.path(), "fake-shell", &format!("export JADE_DIRECTORY=\"$PWD\"\n{RUN_SCRIPT}"))?;
	let home = folder.path().canonicalize()?.display().to_string();

	let service: BTreeMap<String, String> = [
		("HOME", home.as_str()),
		("PATH", "/checkout/.devenv/profile/bin:/usr/bin:/bin"),
		("SHELL", "/checkout/bash"),
		("TMPDIR", "/checkout/temporary"),
		("DEVENV_ROOT", "/checkout"),
		("JADE_STATE_DIRECTORY", "/checkout/state"),
		("LANG", "pt_BR.UTF-8"),
		("LC_CTYPE", "UTF-8"),
		("SSH_AUTH_SOCK", "/run/agent"),
	]
	.map(|(name, value)| return (name.to_owned(), value.to_owned()))
	.into();

	let environment = retry_while_busy(
		|| {
			return HostEnvironment::capture_with(
				&options(shell.clone(), Duration::from_secs(10)),
				&EnvironmentChanges::default(),
				service.clone(),
			);
		},
		|environment| return matches!(environment.fallback(), Some(CaptureError::Spawn { .. })),
	);

	assert_eq!(environment.fallback(), None);

	let value = |name: &str| return environment.variables().get(name).map(String::as_str);
	let shell = shell.display().to_string();
	let user = command_output("/usr/bin/id", &["-un"]);

	for name in ["DEVENV_ROOT", "JADE_STATE_DIRECTORY"] {
		assert_eq!(value(name), None, "{name}");
	}

	assert!(!value("PATH").is_some_and(|path| return path.contains("/checkout")), "{:?}", value("PATH"));
	assert_ne!(value("TMPDIR"), Some("/checkout/temporary"));
	assert_eq!(value("HOME"), Some(home.as_str()));
	assert_eq!(value("JADE_DIRECTORY"), Some(home.as_str()), "the shell starts in the home folder");
	assert_eq!(value("SHELL"), Some(shell.as_str()));
	assert_eq!(value("USER"), user.as_deref().map(str::trim));
	assert_eq!(value("LOGNAME"), user.as_deref().map(str::trim));
	assert_eq!(value("LANG"), Some("pt_BR.UTF-8"));
	assert_eq!(value("LC_CTYPE"), Some("UTF-8"));
	assert_eq!(value("SSH_AUTH_SOCK"), Some("/run/agent"));

	return Ok(());
}

#[test]
fn changes_replace_and_remove_variables() -> TestResult {
	let folder = tempfile::tempdir()?;
	let shell =
		executable(folder.path(), "fake-shell", &format!("export JADE_REMOVED=secret HOME=/from/shell\n{RUN_SCRIPT}"))?;

	let changes = EnvironmentChanges {
		add: BTreeMap::from([("ADDED".to_owned(), "one".to_owned())]),
		replace: BTreeMap::from([("HOME".to_owned(), "/replaced".to_owned())]),
		remove: vec!["JADE_REMOVED".to_owned()],
	};

	let environment = capture_changed(&shell, &changes);

	assert_eq!(environment.fallback(), None);
	assert_eq!(environment.variables().get("HOME").map(String::as_str), Some("/replaced"));
	assert_eq!(environment.variables().get("ADDED").map(String::as_str), Some("one"));
	assert_eq!(environment.variables().get("JADE_REMOVED"), None);

	let output = retry_while_busy(
		|| {
			return Command::new("/bin/sh")
				.env_clear()
				.envs(environment.variables())
				.args(["-c", "echo \"$HOME:${JADE_REMOVED-unset}\""])
				.output();
		},
		|result| return matches!(result, Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy),
	)?;

	assert_eq!(String::from_utf8(output.stdout)?, "/replaced:unset\n");

	return Ok(());
}

#[test]
fn changes_apply_in_the_fallback_too() {
	let changes = EnvironmentChanges {
		replace: BTreeMap::from([("HOME".to_owned(), "/replaced".to_owned())]),
		remove: vec!["PATH".to_owned()],
		..EnvironmentChanges::default()
	};

	let environment = HostEnvironment::capture_with(
		&options(PathBuf::from("/nonexistent/shell"), Duration::from_secs(1)),
		&changes,
		service(),
	);

	assert!(environment.fallback().is_some());
	assert_eq!(environment.variables().get("HOME").map(String::as_str), Some("/replaced"));
	assert_eq!(environment.variables().get("PATH"), None);
}

#[test]
fn hanging_shell_falls_back_after_the_time_limit() -> TestResult {
	let folder = tempfile::tempdir()?;
	let shell = executable(folder.path(), "hanging-shell", "exec sleep 30")?;
	let limit = Duration::from_millis(300);

	let started = Instant::now();
	let environment = HostEnvironment::capture_with(&options(shell, limit), &EnvironmentChanges::default(), service());

	assert!(started.elapsed() < Duration::from_secs(10));
	assert_eq!(environment.fallback(), Some(&CaptureError::TimedOut(limit)));
	assert_eq!(environment.variables(), &service());

	return Ok(());
}

#[test]
fn failing_shell_falls_back() -> TestResult {
	let folder = tempfile::tempdir()?;
	let environment = capture(&executable(folder.path(), "failing-shell", "exit 3")?);

	assert!(matches!(environment.fallback(), Some(CaptureError::Failed(_))));
	assert_eq!(environment.variables(), &service());

	return Ok(());
}

#[test]
fn shell_that_prints_no_environment_falls_back() -> TestResult {
	let folder = tempfile::tempdir()?;
	let environment = capture(&executable(folder.path(), "silent-shell", "echo hello")?);

	assert_eq!(environment.fallback(), Some(&CaptureError::Malformed));

	return Ok(());
}

#[test]
fn restart_reads_the_shell_again() -> TestResult {
	let folder = tempfile::tempdir()?;
	let first = folder.path().join("first");
	let second = folder.path().join("second");

	fs::create_dir(&first)?;
	fs::create_dir(&second)?;
	executable(&second, "tool", "exit 0")?;

	let shell = fake_shell(folder.path(), &first)?;

	assert_eq!(capture(&shell).find_program("tool"), None);

	fake_shell(folder.path(), &second)?;

	assert_eq!(capture(&shell).find_program("tool"), Some(second.join("tool")));

	return Ok(());
}

#[test]
fn programs_with_a_slash_are_not_searched() -> TestResult {
	let folder = tempfile::tempdir()?;
	let program = executable(folder.path(), "direct", "exit 0")?;
	let environment = HostEnvironment::capture_with(
		&options(PathBuf::from("/nonexistent/shell"), Duration::from_secs(10)),
		&EnvironmentChanges::default(),
		service(),
	);

	assert_eq!(environment.find_program(&program.display().to_string()), Some(program));
	assert_eq!(environment.find_program("/nonexistent/direct"), None);

	return Ok(());
}

#[test]
fn hanging_shell_that_left_a_background_process_falls_back_and_ends_it() -> TestResult {
	let folder = tempfile::tempdir()?;
	let file = folder.path().join("background");
	let shell = executable(folder.path(), "hanging-shell", &format!("{}\nwait", start_background_process(&file)))?;
	let limit = Duration::from_millis(1000);

	let environment = retry_while_busy(
		|| {
			return HostEnvironment::capture_with(
				&options(shell.clone(), limit),
				&EnvironmentChanges::default(),
				service(),
			);
		},
		|environment| return matches!(environment.fallback(), Some(CaptureError::Spawn { .. })),
	);

	assert_eq!(environment.fallback(), Some(&CaptureError::TimedOut(limit)));
	assert_gone(background_process(&file));

	return Ok(());
}

/// The reference for the account's shell: the tools that the host used before
/// it read the entry itself.
fn account_shell_from_tools() -> Option<PathBuf> {
	let user = command_output("/usr/bin/id", &["-un"])?;
	let user = user.trim();

	#[cfg(target_os = "macos")]
	let shell = command_output("/usr/bin/dscl", &[".", "-read", &format!("/Users/{user}"), "UserShell"])?
		.trim()
		.strip_prefix("UserShell:")?
		.trim()
		.to_owned();

	#[cfg(not(target_os = "macos"))]
	let shell = command_output("getent", &["passwd", user])?
		.trim()
		.rsplit(':')
		.next()?
		.to_owned();

	return Some(PathBuf::from(shell));
}

fn command_output(program: &str, arguments: &[&str]) -> Option<String> {
	let output = Command::new(program).args(arguments).output().ok()?;

	return output
		.status
		.success()
		.then(|| return String::from_utf8_lossy(&output.stdout).into_owned());
}

#[test]
fn login_shell_is_the_shell_of_the_account_entry() {
	assert_eq!(super::shell::account_shell(), account_shell_from_tools());
}
