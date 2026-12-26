use super::error::PluginHostError;
use std::env;
use std::ffi::OsString;
use wasmtime::Cache;
use wasmtime::CacheConfig;

/// Names the folder of the cache, as an absolute path. The setup script of
/// nextest sets it (`.config/nextest.toml`).
const FOLDER_VARIABLE: &str = "JADE_COMPONENT_CACHE";

/// The compiled code of the plugins that earlier hosts left in the folder of
/// [`FOLDER_VARIABLE`], or nothing without the variable.
///
/// Each test has a host in a process of its own, and compiling the same plugins
/// for each of them was most of what the tests took (T-0214). Only the tests
/// have the feature: a host that a person runs loads no compiled code from the
/// disk.
pub(super) fn from_environment() -> Result<Option<Cache>, PluginHostError> {
	return env::var_os(FOLDER_VARIABLE).map(open).transpose();
}

fn open(folder: OsString) -> Result<Cache, PluginHostError> {
	let mut configuration = CacheConfig::new();

	configuration.with_directory(folder);

	return Cache::new(configuration).map_err(|error| PluginHostError::Engine { detail: format!("{error:#}") });
}
