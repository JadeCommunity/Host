use super::describe::describe;
use super::describe::describe_host;
use super::describe::to_toml;
use super::host::HostSettings;
use crate::agent_status::AgentStatuses;
use crate::configuration::PluginConfiguration;
use crate::plugin::ENABLED_KEY;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::plugin::PluginSettings;
use crate::session_store::RequestFailure;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::HOST_SETTINGS;
use jade_protocol::PluginIdentifier;
use jade_protocol::SettingListResult;
use jade_protocol::SettingSetError;
use jade_protocol::SettingSetParameters;
use jade_protocol::SettingSource;
use jade_protocol::SettingsSnapshot;
use jade_protocol::Update;
use jade_protocol::method::reason::PluginNotFound;
use jade_protocol::method::reason::SettingNotFound;
use jade_protocol::method::reason::SettingSetInFile;
use jade_protocol::method::reason::SettingValueInvalid;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

/// The settings of the plugins and of the host (D-0102): the values that the
/// configuration file sets, which win, and the ones that clients set, which
/// the database keeps.
///
/// Each plugin holds its settings as they are now (see `Plugin::settings`).
/// A change writes the database, resolves the settings of the plugin again
/// and gives them to it, and tells the subscribers of the topic `settings`.
/// A subscription that gives no sequence number starts with a snapshot of
/// every plugin. The sequence numbers live in memory, so they start again with
/// the host (D-0081).
pub struct AllSettings {
	plugins: Arc<PluginHost>,

	/// What the configuration file says about each plugin, by identifier.
	file: BTreeMap<String, PluginConfiguration>,

	host: Arc<HostSettings>,
	store: Arc<SessionStore>,
	statuses: AgentStatuses,

	/// Held while a change is written, given to its plugin and published, so
	/// the updates of the topic come in the order of the changes and a
	/// snapshot matches its sequence number.
	changes: Mutex<()>,

	topic: Topic,
}

/// Whose settings a request changes.
#[derive(Clone, Copy)]
enum Owner<'a> {
	Plugin(&'a Plugin),
	Host(&'a HostSettings),
}

impl AllSettings {
	/// The settings of the plugins of `plugins`, whose configuration file
	/// says `file` about each one, by identifier, with the values that
	/// clients set in `store`. `host` has those of the host itself. A change of a plugin
	/// detects the agents of `statuses` again.
	///
	/// The plugins already have their settings (see `PluginHost::configure`).
	#[must_use]
	pub fn new(
		plugins: Arc<PluginHost>,
		file: BTreeMap<String, PluginConfiguration>,
		host: Arc<HostSettings>,
		store: Arc<SessionStore>,
		statuses: AgentStatuses,
	) -> Arc<Self> {
		return Arc::new_cyclic(|settings: &Weak<Self>| {
			let settings = settings.clone();

			let topic = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return settings.upgrade().map(|settings| return settings.snapshot());
			});

			return Self { plugins, file, host, store, statuses, changes: Mutex::new(()), topic };
		});
	}

	/// The topic `settings`.
	#[must_use]
	pub const fn topic(&self) -> &Topic {
		return &self.topic;
	}

	/// The settings of every plugin and of the host, and the sequence number of
	/// the topic that they reflect.
	#[must_use]
	pub fn list(&self) -> SettingListResult {
		let changes = self.lock();

		let plugins = self.plugins.plugins().map(describe).collect();
		let host = Some(describe_host(&self.host));
		let sequence = self.topic.latest_sequence();
		drop(changes);

		return SettingListResult { plugins, host, sequence };
	}

	/// Keeps the value of `parameters` for its setting, or forgets the value
	/// that the host kept when it gives none, and returns the settings of
	/// the plugin. The next call of the plugin reads the new value, and the
	/// host detects the agents again in the background. A value of the host holds
	/// at once.
	///
	/// # Errors
	///
	/// Fails when no loaded plugin has the identifier, when the plugin has no
	/// setting with the key, when the configuration file sets the setting,
	/// when the value does not pass the setting's check, and when the database
	/// cannot be written.
	pub fn set(
		&self,
		parameters: &SettingSetParameters,
	) -> Result<jade_protocol::PluginSettings, RequestFailure<SettingSetError>> {
		let SettingSetParameters { plugin: identifier, key, value } = parameters;

		let owner = self.owner(identifier).map_err(RequestFailure::rejected)?;

		let current = match owner {
			Owner::Plugin(plugin) => plugin.settings(),
			Owner::Host(host) => host.current(),
		};

		let entry = current.entry(key).ok_or_else(|| {
			return RequestFailure::rejected(SettingNotFound { plugin: identifier.clone(), key: key.clone() });
		})?;

		if entry.source == SettingSource::File {
			return Err(RequestFailure::rejected(SettingSetInFile { plugin: identifier.clone(), key: key.clone() }));
		}

		let value = value
			.as_ref()
			.map(|value| {
				let value = to_toml(value)?;
				entry.setting.kind.check(&value)?;

				return Ok(value);
			})
			.transpose()
			.map_err(|problem| {
				return RequestFailure::rejected(SettingValueInvalid {
					plugin: identifier.clone(),
					key: key.clone(),
					problem,
				});
			})?;

		drop(current);

		let changes = self.lock();

		match &value {
			Some(value) => self.store.set_setting(identifier.as_str(), key, value)?,
			None => self.store.remove_setting(identifier.as_str(), key)?,
		}

		let stored = self.store.plugin_settings(identifier.as_str())?;

		let plugin = match owner {
			Owner::Plugin(plugin) => plugin,
			Owner::Host(host) => {
				host.update(&stored);

				let described = describe_host(host);
				self.topic.publish(&Update::SettingsHost(described.clone()));

				return Ok(described);
			}
		};

		let described = self.update(plugin, &stored);
		drop(changes);

		// Detection follows the program and the settings, so the agents may show another state.
		let statuses = self.statuses.clone();

		tokio::spawn(async move {
			statuses.refresh().await;
		});

		return Ok(described);
	}

	/// Turns `plugin` on or off, and keeps that. It is so for every call that starts from
	/// now on, and what runs of it goes on, which `PluginSwitches` ends. Nothing changes
	/// for a plugin that is so already.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub(crate) fn switch(&self, plugin: &Plugin, enabled: bool) -> Result<jade_protocol::PluginSettings, StoreError> {
		let identifier = plugin.manifest().identifier.as_str();
		let changes = self.lock();

		if plugin.is_on() == enabled {
			return Ok(describe(plugin));
		}

		// A plugin is on when nobody says anything.
		if enabled {
			self.store.remove_setting(identifier, ENABLED_KEY)?;
		} else {
			self.store.set_setting(identifier, ENABLED_KEY, &toml::Value::Boolean(false))?;
		}

		let described = self.update(plugin, &self.store.plugin_settings(identifier)?);
		drop(changes);

		return Ok(described);
	}

	/// Gives `plugin` its settings, with those that the host keeps in `stored`, and tells
	/// the subscribers.
	fn update(&self, plugin: &Plugin, stored: &BTreeMap<String, toml::Value>) -> jade_protocol::PluginSettings {
		let file = self.file.get(&plugin.manifest().identifier);

		plugin.set_settings(PluginSettings::resolve(plugin.manifest(), file, Some(stored)));

		let described = describe(plugin);
		self.topic.publish(&Update::SettingsPlugin(described.clone()));

		return described;
	}

	/// Whose settings `identifier` names.
	fn owner(&self, identifier: &PluginIdentifier) -> Result<Owner<'_>, PluginNotFound> {
		if identifier.as_str() == HOST_SETTINGS {
			return Ok(Owner::Host(&self.host));
		}

		return self
			.plugins
			.plugin(identifier.as_str())
			.map(Owner::Plugin)
			.ok_or_else(|| return PluginNotFound { plugin: identifier.clone() });
	}

	fn snapshot(&self) -> Snapshot {
		let SettingListResult { plugins, host, sequence } = self.list();
		let snapshot = SettingsSnapshot { plugins, host };

		return Snapshot { sequence, payload: Payload::from(&Update::SettingsSnapshot(snapshot)) };
	}

	fn lock(&self) -> MutexGuard<'_, ()> {
		// The guard protects no data, only the order of writes and
		// publications.
		return self.changes.lock().unwrap_or_else(PoisonError::into_inner);
	}
}
