//! The Jade host, as a library. The `jade` binary runs it.

pub mod agent;
pub mod agent_status;
pub mod changes;
pub mod configuration;
pub mod environment;
pub mod event_log;
pub mod files;
mod line_diff;
pub mod plugin;
pub mod plugin_switch;
mod process;
pub mod project;
pub mod session_store;
pub mod settings;
pub mod socket;
pub mod state;
pub mod status;
pub mod stop;
mod worktree;

#[cfg(test)]
mod test_support;
