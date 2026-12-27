use crate::configuration::DEFAULT_START_LIMIT;
use crate::configuration::SessionsConfiguration;
use std::time::Duration;

/// How long an agent that the host asks to stop has before the host kills it,
/// when the host sets no other value.
pub const DEFAULT_STOP_GRACE: Duration = Duration::from_secs(5);

/// How long the agent of a session that another one started, or that settled,
/// rests before the host ends it, when the host sets no other value.
///
/// The parent mostly writes to a session again soon after its report, and an
/// agent that rests takes 115 to 245 MB (T-0198).
pub const DEFAULT_REST_LIMIT: Duration = Duration::from_mins(10);

/// How long a started session waits for the person before its parent hears of it,
/// when the host sets no other value.
pub const DEFAULT_WAITING_NOTICE: Duration = Duration::from_mins(10);

/// How often the host looks for a session that waits although nobody goes on with what
/// it waits for, when the host sets no other value.
pub const DEFAULT_SILENCE_LOOK: Duration = Duration::from_mins(1);

/// How long an agent that rests has to set an effort that a person picked with a
/// model, when the host sets no other value. Prompts wait for it meanwhile.
pub const DEFAULT_EFFORT_LIMIT: Duration = Duration::from_secs(10);

/// How long the host waits for something better after options that say that the agent
/// does not take such an effort, when the host sets no other value.
pub const DEFAULT_EFFORT_DOUBT: Duration = Duration::from_secs(1);

/// How long the command that makes a worktree may take, when the host sets no other value.
/// One that prepares a repository with devenv takes about 13 seconds here (T-0209), and one
/// that has to build or download something takes minutes.
pub const DEFAULT_WORKTREE_LIMIT: Duration = Duration::from_mins(10);

/// The time limits of the sessions of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionOptions {
	/// How long the agent has, once its process runs, to write its first
	/// line. When it passes, the host ends the process and the session shows
	/// an error that names the limit (D-0080).
	pub start_limit: Duration,

	/// How long an agent has to end after the host asks it to, with
	/// `SIGTERM`, before the host kills it.
	pub stop_grace: Duration,

	/// How long the agent of a session that another one started rests before the
	/// host ends it. The next message starts it again. The same holds for a
	/// settled session whose agent started for a change of an option.
	pub rest_limit: Duration,

	/// How long a started session waits for the person before its parent hears of
	/// it, once, so that it can go on with something else.
	pub waiting_notice: Duration,

	/// How often the host looks for a session that waits although nobody goes on with
	/// what it waits for.
	pub silence_look: Duration,

	/// How long an agent that rests has to set an effort that a person picked
	/// with a model. When it passes, the prompts that wait go, and the pick is
	/// answered with an error.
	pub effort_limit: Duration,

	/// How long the host waits for something better after options that say that the
	/// agent does not take such an effort.
	pub effort_doubt: Duration,

	/// How long the command that makes a worktree may take. It is ended then, and the
	/// session shows an error that names the limit.
	pub worktree_limit: Duration,
}

impl Default for SessionOptions {
	fn default() -> Self {
		return Self {
			start_limit: DEFAULT_START_LIMIT,
			stop_grace: DEFAULT_STOP_GRACE,
			rest_limit: DEFAULT_REST_LIMIT,
			waiting_notice: DEFAULT_WAITING_NOTICE,
			silence_look: DEFAULT_SILENCE_LOOK,
			effort_limit: DEFAULT_EFFORT_LIMIT,
			effort_doubt: DEFAULT_EFFORT_DOUBT,
			worktree_limit: DEFAULT_WORKTREE_LIMIT,
		};
	}
}

impl From<&SessionsConfiguration> for SessionOptions {
	fn from(configuration: &SessionsConfiguration) -> Self {
		return Self { start_limit: configuration.start_limit(), ..Self::default() };
	}
}
