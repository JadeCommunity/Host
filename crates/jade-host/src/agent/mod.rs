//! The driver runtime (D-0080): the host starts the program of an agent,
//! passes each line that the program prints to the driver of the agent's
//! plugin, and carries out the actions that the driver returns.
//!
//! Each session that runs an agent has a task of its own. The task owns the
//! agent's process and handles one event at a time, in the order the events
//! come: a line of output, a command of a client, the end of the process, a
//! time limit. So the driver gets the lines of a session in order, and never
//! two calls at once (D-0055).
//!
//! [`Sessions`] keeps the sessions of the host, with the session store
//! (T-0011), and [`add_session_methods`] serves them on the socket. The
//! projects they belong to are in [`crate::project`] (T-0024).
//!
//! A prompt that comes while a turn runs waits in the queue of its session, and
//! the task gives it to the agent when the turn finished (T-0021).
//!
//! The host also runs an agent once, outside any session, so that it lists
//! the models it offers (T-0078). The driver says how, and [`ListingOptions`]
//! says where and for how long.

pub use self::identity::AgentAccess;
pub use self::identity::SECRET_VARIABLE;
pub use self::identity::SOCKET_VARIABLE;
pub use self::letter::in_line;
pub use self::letter::quote;
pub use self::listing::DEFAULT_LISTING_LIMIT;
pub use self::listing::ListingOptions;
pub use self::methods::add_session_methods;
pub use self::options::SessionOptions;
pub use self::sessions::AgentRuntime;
pub use self::sessions::Sessions;
pub(crate) use self::signs::SessionSign;

mod effort;
pub(crate) mod identifier;
mod identity;
mod letter;
pub(crate) mod listing;
mod methods;
mod options;
mod output;
mod process;
mod prompt;
mod record;
mod run;
mod sessions;
mod signs;
mod standard_error;
mod started;
mod starts;
mod thought;
mod title;
mod worktrees;

#[cfg(test)]
pub(crate) mod tests;
