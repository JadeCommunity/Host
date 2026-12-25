//! The settings of the plugins of a profile (D-0085, D-0102), and of the host.
//!
//! [`ProfileSettings`] lists the settings of each plugin with their values,
//! and changes a value, which it keeps in the profile's database. A key that
//! the configuration file sets wins, and a client cannot change it. The new
//! value reaches the next call of the plugin, so the next start of the agent
//! and the next detection, and the host detects the agents again at once.
//! [`HostSettings`] are those of the host itself, which are listed and changed the
//! same way (T-0200). [`add_setting_methods`] serves `setting/list`, `setting/set` and the
//! topic `settings` on the socket.

pub use self::host::HostSettings;
pub use self::methods::add_setting_methods;
pub use self::profile::ProfileSettings;

mod describe;
mod host;
mod methods;
mod profile;

#[cfg(test)]
mod tests;
