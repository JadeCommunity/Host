//! How the host knows whose agent asks something through `jade mcp` (T-0200).

use super::identifier::random_identifier;
use jade_protocol::SessionSecret;
use std::path::PathBuf;
use tokio::process::Command;

/// The variable with the program that an agent runs as `jade mcp`.
const PROGRAM_VARIABLE: &str = "JADE_PROGRAM";

/// The variable with the socket of the host, for `jade mcp`.
pub const SOCKET_VARIABLE: &str = "JADE_SOCKET";

/// The variable with the secret of the process of an agent, for `jade mcp`.
pub const SECRET_VARIABLE: &str = "JADE_SESSION_SECRET";

/// What stands in the place of a secret that an agent wrote.
const HIDDEN: &str = "[secret of the session]";

/// Where an agent finds the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAccess {
	/// The `jade` program that runs the host.
	pub program: PathBuf,

	/// The socket that the host listens on.
	pub socket: PathBuf,
}

/// What the process of an agent gets to ask the host as the agent of its session.
#[derive(Debug, Clone)]
pub(super) struct AgentIdentity {
	access: AgentAccess,
	secret: SessionSecret,
}

impl AgentIdentity {
	/// An identity with a new secret.
	pub(super) fn new(access: AgentAccess) -> Self {
		return Self { access, secret: SessionSecret::new(random_identifier()) };
	}

	pub(super) const fn secret(&self) -> &SessionSecret {
		return &self.secret;
	}

	/// Gives `command` the variables of `identity`, and takes away those that the
	/// host itself got, as one that an agent started. Without an identity it only
	/// takes them away.
	pub(super) fn give_to(identity: Option<&Self>, command: &mut Command) {
		for variable in [PROGRAM_VARIABLE, SOCKET_VARIABLE, SECRET_VARIABLE] {
			command.env_remove(variable);
		}

		if let Some(Self { access, secret }) = identity {
			command
				.env(PROGRAM_VARIABLE, &access.program)
				.env(SOCKET_VARIABLE, &access.socket)
				.env(SECRET_VARIABLE, secret.reveal());
		}
	}

	/// Hides the secret in a line that the agent wrote, as after a command that
	/// prints its variables, so that no transcript, error or log shows it. The
	/// line stays valid JSON.
	pub(super) fn hide_in(&self, line: &mut String) {
		if line.contains(self.secret.reveal()) {
			*line = line.replace(self.secret.reveal(), HIDDEN);
		}
	}
}
