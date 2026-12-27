//! The worktrees in which sessions work (D-0175, T-0248).
//!
//! [`plan`] checks what a client chose for a new session, and says where each worktree
//! goes: `Worktrees/<repository>/<branch>` beside the first folder of the repository. It
//! only asks git, and changes nothing. [`Maker`] makes one, with the command that a person
//! wrote for the project or with `git worktree add`.
//!
//! Who has which worktree, and what happens when the host ends in between, is in
//! [`crate::agent`], beside the sessions.

pub use self::choice::Plan;
pub use self::choice::plan;
pub use self::choice::worktrees_folder_of;
pub use self::command::CommandLimits;
pub use self::command::Stop;
pub use self::command::StopReceiver;
pub use self::command::StopSender;
pub use self::command::stop_channel;
pub use self::git::Git;
pub use self::git::real_path;
pub use self::making::Maker;
pub use self::making::NotMade;
pub use self::making::Place;
pub use self::output::Output;

mod choice;
mod command;
mod git;
mod making;
mod output;

#[cfg(test)]
pub mod tests;
