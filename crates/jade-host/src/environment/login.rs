//! The environment that the login shell starts with.
//!
//! The host inherits the variables of whatever started it: the application, a
//! terminal, a devenv shell of a checkout, or an agent of another host. None
//! of that is for the agents, so the shell starts as in a new window of the
//! terminal, with what the login of the person gives, and its startup files
//! add the rest (T-0158).

use nix::unistd::Uid;
use nix::unistd::User;
use std::collections::BTreeMap;
use std::path::Path;

#[cfg(target_os = "macos")]
use std::process::Command;

/// The search path before any startup file ran, as launchd gives it to an
/// application.
#[cfg(target_os = "macos")]
const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[cfg(not(target_os = "macos"))]
const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// What belongs to the login session and no startup file sets: the language,
/// the agent that holds the SSH keys, and the desktop and the message bus of
/// Linux.
const SESSION_VARIABLES: [&str; 8] = [
	"DBUS_SESSION_BUS_ADDRESS",
	"DISPLAY",
	"LANG",
	"LANGUAGE",
	"SSH_AUTH_SOCK",
	"WAYLAND_DISPLAY",
	"XAUTHORITY",
	"XDG_RUNTIME_DIR",
];

/// The categories of the language, such as `LC_CTYPE`.
const LANGUAGE_PREFIX: &str = "LC_";

/// The variables that `shell` starts with, on behalf of a host whose own
/// environment is `service`.
///
/// The home folder is the one of the host, which also finds its files there,
/// and otherwise the one of the account.
pub(super) fn login_environment(shell: &Path, service: &BTreeMap<String, String>) -> BTreeMap<String, String> {
	let account = User::from_uid(Uid::current()).ok().flatten();
	let kept = |name: &str| return service.get(name).cloned();

	let home = kept("HOME").or_else(|| return account.as_ref().map(|user| return user.dir.display().to_string()));
	let user = account.map(|user| return user.name).or_else(|| return kept("USER"));

	let mut variables: BTreeMap<String, String> = service
		.iter()
		.filter(|(name, _)| return SESSION_VARIABLES.contains(&name.as_str()) || name.starts_with(LANGUAGE_PREFIX))
		.map(|(name, value)| return (name.clone(), value.clone()))
		.collect();

	let own = [
		("HOME", home),
		("LOGNAME", user.clone()),
		("USER", user),
		("PATH", Some(SYSTEM_PATH.to_owned())),
		("SHELL", Some(shell.display().to_string())),
		("TMPDIR", temporary_directory(service)),
	];

	variables.extend(
		own.into_iter()
			.filter_map(|(name, value)| return Some((name.to_owned(), value?))),
	);

	return variables;
}

/// The folder for temporary files of the person. The system has the answer,
/// because a Nix shell sets `TMPDIR` to a folder of its own.
#[cfg(target_os = "macos")]
fn temporary_directory(service: &BTreeMap<String, String>) -> Option<String> {
	return Command::new("/usr/bin/getconf")
		.arg("DARWIN_USER_TEMP_DIR")
		.output()
		.ok()
		.filter(|output| return output.status.success())
		.map(|output| return String::from_utf8_lossy(&output.stdout).trim().to_owned())
		.filter(|folder| return !folder.is_empty())
		.or_else(|| return service.get("TMPDIR").cloned());
}

/// A login on Linux has no `TMPDIR`, unless a startup file sets one.
#[cfg(not(target_os = "macos"))]
const fn temporary_directory(_service: &BTreeMap<String, String>) -> Option<String> {
	return None;
}
