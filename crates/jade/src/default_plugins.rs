//! The default plugins that the binary carries (D-0084).
//!
//! `default-plugins.toml` pins the release that they come from (D-0110), and
//! the build script of this crate turns it into [`DEFAULT_PLUGINS`]. Each
//! plugin is a manifest and the files that it names, held in the binary as
//! data. A binary that runs alone, in any folder, has all of them. The binary
//! also has [`RUNNER`], which runs the plugins in JavaScript (D-0112).
//!
//! Load them with [`PluginHost::load_with_defaults`](jade_host::plugin::PluginHost::load_with_defaults).

use jade_host::plugin::EmbeddedFile;
use jade_host::plugin::EmbeddedPlugin;

include!(concat!(env!("OUT_DIR"), "/default_plugins.rs"));

/// The folder of a test that gets the files that the agents of the plugins read.
#[cfg(test)]
const AGENT_FILES: &str = "agent-files";

#[cfg(test)]
mod claude_code;
#[cfg(test)]
mod pi;
#[cfg(test)]
mod tests;
