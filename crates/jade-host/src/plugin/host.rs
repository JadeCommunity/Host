use super::agent::AgentDeclaration;
use super::epoch::EpochTicker;
use super::error::CallError;
use super::error::LoadError;
use super::error::ManifestError;
use super::error::PluginHostError;
use super::limits::PluginLimits;
use super::loaded::AgentStatus;
use super::loaded::Plugin;
use super::log::PluginLog;
use super::manifest::MANIFEST_FILE_NAME;
use super::manifest::Manifest;
use super::options::PluginOptions;
use super::runner::SharedRunner;
use super::settings::PluginSettings;
use super::settings::SettingsProblem;
use super::source::EmbeddedPlugin;
use super::source::PluginFiles;
use super::source::PluginOrigin;
use crate::configuration::Configuration;
use crate::environment::HostEnvironment;
use crate::session_store::StoredSettings;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use wasmtime::Config;
use wasmtime::Engine;

/// How much stack the code of a plugin may use. The runner needs this much, so
/// that JavaScript that recurses gets an error of its own at the limit of the
/// engine in it, before the instance traps here (the README of `jade-runner`).
/// Memory of the stack that no code touched is not used.
const STACK_BYTES: usize = 8 * 1024 * 1024;

/// The stack of a call: that of the plugin, and room for the functions of the
/// host that it calls.
const FIBER_BYTES: usize = STACK_BYTES + 2 * 1024 * 1024;

/// A plugin that did not load, and why. `jade status` shows both.
#[derive(Debug)]
pub struct PluginFailure {
	/// Where the plugin came from.
	pub origin: PluginOrigin,

	/// The identifier from the manifest, when the manifest was read.
	pub identifier: Option<String>,

	/// Why the plugin did not load.
	pub error: LoadError,
}

impl fmt::Display for PluginFailure {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return write!(formatter, "{}: {}", self.origin, self.error);
	}
}

/// The plugins of one host, loaded and ready to be called: the default plugins
/// that the host program carries, and the plugins of a folder.
///
/// Loading reads each manifest, checks it, and compiles the component, or the
/// runner once for all the plugins that have a `server.js` (D-0112). It runs no
/// plugin code: instances come on the first call (D-0055).
pub struct PluginHost {
	plugins: BTreeMap<String, Plugin>,
	failures: Vec<PluginFailure>,
	settings_problems: Vec<SettingsProblem>,
	// Declared last, so the ticker stops after the plugins drop.
	_ticker: EpochTicker,
}

impl PluginHost {
	/// Loads every plugin in the subfolders of `directory`.
	///
	/// A plugin that does not load is not an error of the host: it goes to
	/// [`failures`](Self::failures) with its reason. `environment` gives the
	/// `PATH` that plugins search for the programs their manifests name. The host
	/// has no runner and no log ([`PluginOptions::new`]).
	///
	/// # Errors
	///
	/// Returns an error when `directory` cannot be read or the WebAssembly
	/// engine cannot start.
	pub fn load(directory: &Path, limits: PluginLimits, environment: HostEnvironment) -> Result<Self, PluginHostError> {
		return Self::load_with_defaults(&[], Some(directory), PluginOptions::new(limits, environment));
	}

	/// Loads the `defaults` from memory, then every plugin in the subfolders
	/// of `directory`, when there is one, and runs them with `options`.
	///
	/// A default plugin goes through the same checks as a plugin in a folder,
	/// and comes approved (D-0034, D-0084). It loads first, so a plugin of the
	/// folder cannot take its identifier. Without a `directory`, nothing on the
	/// disk is read.
	///
	/// # Errors
	///
	/// Returns an error when `directory` cannot be read or the WebAssembly
	/// engine cannot start.
	pub fn load_with_defaults(
		defaults: &[EmbeddedPlugin],
		directory: Option<&Path>,
		options: PluginOptions,
	) -> Result<Self, PluginHostError> {
		let mut configuration = Config::new();
		configuration
			.wasm_component_model(true)
			.epoch_interruption(true)
			.max_wasm_stack(STACK_BYTES)
			.async_stack_size(FIBER_BYTES);

		let engine = Engine::new(&configuration)
			.map_err(|error| return PluginHostError::Engine { detail: format!("{error:#}") })?;

		let ticker = EpochTicker::start(engine.clone())
			.map_err(|error| return PluginHostError::Engine { detail: error.to_string() })?;

		let folders = directory.map(plugin_folders).transpose()?.unwrap_or_default();

		let mut loader = Loader {
			engine: &engine,
			runner: SharedRunner::new(options.runner),
			limits: options.limits,
			environment: Arc::new(options.environment),
			log: options.log,
			plugins: BTreeMap::new(),
			failures: Vec::new(),
		};

		for default in defaults {
			loader.add(load_embedded(&loader, default));
		}

		for folder in folders {
			loader.add(load_folder(&loader, &folder));
		}

		let Loader { plugins, failures, .. } = loader;

		return Ok(Self { plugins, failures, settings_problems: Vec::new(), _ticker: ticker });
	}

	/// Reads the settings of every loaded plugin from `configuration` (D-0085),
	/// and from `profile`, the values that the profile keeps by plugin and by
	/// key (D-0102). The file wins.
	///
	/// A value that is not valid does not stop the host: the setting takes its
	/// default, and the problem goes to [`settings_problems`](Self::settings_problems).
	/// The calls that start after it read the new settings.
	pub fn configure(&mut self, configuration: &Configuration, profile: &StoredSettings) {
		let mut problems = Vec::new();

		for (identifier, plugin) in &self.plugins {
			let settings = PluginSettings::resolve(
				plugin.manifest(),
				configuration.plugins.get(identifier),
				profile.get(identifier),
			);

			problems.extend(settings.problems().iter().cloned());
			plugin.set_settings(settings);
		}

		for identifier in configuration.plugins.keys() {
			if !self.plugins.contains_key(identifier) {
				problems.push(SettingsProblem::UnknownPlugin { plugin: identifier.clone() });
			}
		}

		self.settings_problems = problems;
	}

	/// What was wrong in the configuration of the plugins when
	/// [`configure`](Self::configure) last ran.
	#[must_use]
	pub fn settings_problems(&self) -> &[SettingsProblem] {
		return &self.settings_problems;
	}

	/// The plugins that loaded, ordered by identifier.
	pub fn plugins(&self) -> impl Iterator<Item = &Plugin> {
		return self.plugins.values();
	}

	/// The loaded plugin with this identifier.
	#[must_use]
	pub fn plugin(&self, identifier: &str) -> Option<&Plugin> {
		return self.plugins.get(identifier);
	}

	/// The plugins that did not load, in the order of their folders.
	#[must_use]
	pub fn failures(&self) -> &[PluginFailure] {
		return &self.failures;
	}

	/// The agents that the loaded plugins declare, with the identifier of the
	/// plugin that declares each. Listing them runs no plugin.
	pub fn agents(&self) -> impl Iterator<Item = (&str, &AgentDeclaration)> {
		return self.plugins.values().flat_map(|plugin| {
			let identifier = plugin.manifest().identifier.as_str();

			return plugin.manifest().agents.iter().map(move |agent| return (identifier, agent));
		});
	}

	/// Asks a plugin about one of its agents.
	///
	/// # Errors
	///
	/// Returns an error when no loaded plugin has this identifier, or when the
	/// call fails (see [`Plugin::detect`]).
	pub async fn detect(&self, plugin: &str, agent: &str) -> Result<AgentStatus, CallError> {
		return self
			.plugins
			.get(plugin)
			.ok_or_else(|| return CallError::UnknownPlugin { identifier: plugin.to_owned() })?
			.detect(agent)
			.await;
	}
}

/// What loading needs, and what it has loaded so far.
pub(super) struct Loader<'a> {
	pub(super) engine: &'a Engine,
	pub(super) runner: SharedRunner<'a>,
	pub(super) limits: PluginLimits,
	pub(super) environment: Arc<HostEnvironment>,
	pub(super) log: PluginLog,
	plugins: BTreeMap<String, Plugin>,
	failures: Vec<PluginFailure>,
}

impl Loader<'_> {
	/// Keeps a loaded plugin, unless another one has its identifier.
	fn add(&mut self, result: Result<Plugin, Box<PluginFailure>>) {
		let plugin = match result {
			Ok(plugin) => plugin,
			Err(failure) => {
				self.failures.push(*failure);

				return;
			}
		};

		let identifier = plugin.manifest().identifier.clone();

		let Some(first) = self.plugins.get(&identifier).map(|first| return first.origin().clone()) else {
			self.plugins.insert(identifier, plugin);

			return;
		};

		self.failures.push(PluginFailure {
			error: LoadError::DuplicateIdentifier { identifier: identifier.clone(), origin: first },
			identifier: Some(identifier),
			origin: plugin.origin().clone(),
		});
	}

	/// Checks the manifest text and loads the plugin whose files are `files`.
	fn load(
		&self,
		files: &PluginFiles,
		origin: PluginOrigin,
		manifest: Result<Manifest, ManifestError>,
	) -> Result<Plugin, Box<PluginFailure>> {
		let manifest = match manifest {
			Ok(manifest) => manifest,
			Err(error) => return Err(Box::new(PluginFailure { origin, identifier: None, error: error.into() })),
		};

		let identifier = manifest.identifier.clone();

		return Plugin::load(self, files, origin.clone(), manifest)
			.map_err(|error| return Box::new(PluginFailure { origin, identifier: Some(identifier), error }));
	}
}

/// The subfolders of `directory`, in order.
fn plugin_folders(directory: &Path) -> Result<Vec<PathBuf>, PluginHostError> {
	let read_error = |source| return PluginHostError::ReadDirectory { path: directory.to_path_buf(), source };
	let mut folders = Vec::new();

	for entry in fs::read_dir(directory).map_err(read_error)? {
		let path = entry.map_err(read_error)?.path();

		if path.is_dir() {
			folders.push(path);
		}
	}

	folders.sort();

	return Ok(folders);
}

fn load_folder(loader: &Loader, folder: &Path) -> Result<Plugin, Box<PluginFailure>> {
	let manifest = Manifest::load(&folder.join(MANIFEST_FILE_NAME));
	let files = PluginFiles::Folder(folder);

	return loader.load(&files, PluginOrigin::Folder(folder.to_path_buf()), manifest);
}

fn load_embedded(loader: &Loader, plugin: &EmbeddedPlugin) -> Result<Plugin, Box<PluginFailure>> {
	let files = PluginFiles::Embedded(plugin.files());

	return loader.load(&files, PluginOrigin::Embedded(plugin.name().to_owned()), Manifest::parse(plugin.manifest()));
}
