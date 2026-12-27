//! The host's side of the plugin API: manifests, loading, wasmtime instances
//! that run inside limits, and the calls of a driver (D-0032, D-0034, D-0055,
//! D-0080).
//!
//! The code of a plugin is a component, or a `server.js` that the runner
//! executes (D-0112).

pub use self::agent::AgentDeclaration;
pub(crate) use self::background::find_allowed;
pub use self::bindings::exports::jade::host::agents::SignIn;
pub use self::bindings::exports::jade::host::agents::Status as AgentStatus;
pub use self::bindings::exports::jade::host::agents::Support as VersionSupport;
pub use self::changes::AskError;
pub use self::driver::DriverAction;
pub use self::driver::DriverCommand;
pub use self::driver::ListingAnswer;
pub use self::driver::ModelListing;
pub use self::driver::SessionLaunch;
pub use self::driver::SessionStart;
pub use self::error::CallError;
pub use self::error::LoadError;
pub use self::error::ManifestError;
pub use self::error::PluginHostError;
pub use self::host::PluginFailure;
pub use self::host::PluginHost;
pub use self::limits::PluginLimits;
pub use self::loaded::LookRequest;
pub use self::loaded::Plugin;
pub use self::log::PLUGIN_LOG_FILE_NAME;
pub use self::log::PluginLog;
pub use self::manifest::Export;
pub use self::manifest::Interface;
pub use self::manifest::MANIFEST_FILE_NAME;
pub use self::manifest::Manifest;
pub use self::manifest::SUPPORTED_HOST_API;
pub use self::options::PluginOptions;
pub use self::programs::AgentProgram;
pub use self::programs::ProgramAccess;
pub use self::setting::Choice;
pub use self::setting::RESERVED_SETTING_KEYS;
pub use self::setting::Setting;
pub use self::setting::SettingError;
pub use self::setting::SettingKind;
pub use self::setting::SettingValue;
pub use self::settings::AgentLaunch;
pub use self::settings::Availability;
pub(crate) use self::settings::ENABLED_KEY;
pub use self::settings::PluginSettings;
pub use self::settings::SettingEntry;
pub use self::settings::SettingsProblem;
pub use self::settings::StandardSettings;
pub use self::source::EmbeddedFile;
pub use self::source::EmbeddedPlugin;
pub use self::source::PluginOrigin;
pub use self::view::DeclaredViewKind;
pub use self::view::ViewDeclaration;

pub mod bindings;

mod agent;
mod agent_files;
mod background;
mod changes;
#[cfg(feature = "component-cache")]
mod component_cache;
mod driver;
mod epoch;
mod error;
mod host;
mod limits;
mod loaded;
mod log;
mod manifest;
mod options;
mod programs;
mod runner;
mod runtime;
mod setting;
mod settings;
mod source;
mod view;

#[cfg(test)]
mod tests;
