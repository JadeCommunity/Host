//! What a program that runs beside a plugin finds in its environment.

use tokio::process::Command;

/// The variables of the host that a program gets, and no other. Git and the
/// programs that it starts are found on `PATH`. The other two say where the
/// person's configuration of git is, with the files that git ignores everywhere.
const INHERITED: &[&str] = &["PATH", "HOME", "XDG_CONFIG_HOME"];

/// What git gets so that it waits for nobody, and runs nothing that a repository
/// names while it only looks.
const SET: &[(&str, &str)] = &[
	// A name or a password that is missing is an error. Without the empty program, git asks through `core.askPass`.
	("GIT_TERMINAL_PROMPT", "0"),
	("GIT_ASKPASS", ""),
	("GIT_SSH_COMMAND", "ssh -o BatchMode=yes"),
	// An editor that opens for a message would wait for the person.
	("GIT_EDITOR", "false"),
	("GIT_SEQUENCE_EDITOR", "false"),
	// A status in the background otherwise takes the lock of the index, and the commit of an agent fails.
	("GIT_OPTIONAL_LOCKS", "0"),
	// These win over every file of configuration. The empty helper takes all the others away, also those of one
	// address, because a helper can open a window. The monitor is a program that a repository can name.
	("GIT_CONFIG_COUNT", "2"),
	("GIT_CONFIG_KEY_0", "credential.helper"),
	("GIT_CONFIG_VALUE_0", ""),
	("GIT_CONFIG_KEY_1", "core.fsmonitor"),
	("GIT_CONFIG_VALUE_1", "false"),
];

/// Gives `command` its whole environment. `variable` finds a variable of the host.
pub(in crate::plugin) fn set_environment<'a>(command: &mut Command, variable: impl Fn(&str) -> Option<&'a String>) {
	command.env_clear();
	command.envs(
		INHERITED
			.iter()
			.filter_map(|name| return variable(name).map(|value| return (name, value))),
	);
	command.envs(SET.iter().copied());
}
