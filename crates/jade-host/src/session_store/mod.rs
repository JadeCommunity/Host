//! The session store (D-0041): the index of the sessions, and a
//! cache of each transcript with the log of its recent updates, in one SQLite
//! database.
//!
//! The agent's own history is the source of a transcript (D-0041), and
//! reading it waits for a later milestone (D-0086). Until then the cache is
//! the transcript of every session, and a client reads it without starting
//! the agent.
//!
//! Every update of a session has a sequence number on the session's topic. A
//! client that subscribes with the last number it saw gets the updates after
//! it from the log, and a snapshot when it gives none or the log no longer
//! reaches back to its number (D-0083). Streamed chunks stay in the log, and
//! the cache merges them into their message.
//!
//! The images of the prompts are in the same database, and a client reads each
//! one by itself (T-0022). So are the prompts that wait in the queue of a session
//! (T-0021), and the work that one session asked of another (T-0200, D-0169).
//!
//! The projects (D-0045) are in the same database, with
//! methods of [`SessionStore`] in `projects`, and so are the values of plugin
//! settings that a client set (D-0102), with methods in `settings`.
//!
//! [`SessionIndex`] serves the topic `index`. [`SessionCache`] keeps one
//! session, under the lock of its owner. [`SessionStore`] is the database.

pub(crate) use self::assignments::Assignment;
pub(crate) use self::assignments::Stage;
pub(crate) use self::cache::Besides;
pub(crate) use self::cache::SessionCache;
#[cfg(test)]
pub(crate) use self::cache::SessionFacts;
pub(crate) use self::cache::Watcher;
pub use self::database::DATABASE_FILE_NAME;
pub(crate) use self::database::SessionPick;
pub use self::database::SessionStore;
pub(crate) use self::database::StoredSession;
pub(crate) use self::deleted::DeletedSession;
pub use self::error::StoreError;
pub use self::failure::RequestFailure;
pub use self::images::StoredImage;
pub(crate) use self::index::SessionIndex;
pub(crate) use self::model::SessionContent;
pub use self::projects::StoredProject;
pub(crate) use self::requests::Ask;
pub(crate) use self::requests::Requests;
pub use self::settings::StoredSettings;

mod assignments;
mod backup;
mod cache;
mod database;
mod deleted;
mod error;
mod failure;
mod images;
mod index;
mod lines;
mod model;
mod projects;
mod queue;
mod requests;
mod settings;
mod writes;

#[cfg(test)]
pub(crate) mod tests;
