use super::describe::describe;
use super::describe::to_toml;
use super::failure::SettingFailure;
use crate::agent_status::AgentStatuses;
use crate::configuration::PluginConfiguration;
use crate::plugin::PluginHost;
use crate::plugin::PluginSettings;
use crate::plugin::SettingSource;
use crate::session_store::SessionStore;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::SettingListResult;
use jade_protocol::SettingSetParameters;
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

/// The settings of the plugins of a profile (D-0102): the values that the
/// configuration file sets, which win, and the ones that clients set, which
/// the profile's database keeps.
///
/// Each plugin holds its settings as they are now (see `Plugin::settings`).
/// A change writes the database, resolves the settings of the plugin again
/// and gives them to it, and tells the subscribers of the topic `settings`.
/// A subscription that gives no sequence number starts with a snapshot of
/// every plugin. The sequence numbers live in memory, so they start again with
/// the host (D-0081).
pub struct ProfileSettings {
	plugins: Arc<PluginHost>,

	/// What the configuration file says about each plugin, by identifier.
	file: BTreeMap<String, PluginConfiguration>,

	store: Arc<SessionStore>,
	statuses: AgentStatuses,

	/// Held while a change is written, given to its plugin and published, so
	/// the updates of the topic come in the order of the changes and a
	/// snapshot matches its sequence number.
	changes: Mutex<()>,

	topic: Topic,
}

impl ProfileSettings {
	/// The settings of the plugins of `plugins`, whose configuration file
	/// says `file` about each one, by identifier, and whose profile keeps its
	/// values in `store`. A change detects the agents of `statuses` again.
	///
	/// The plugins already have their settings (see `PluginHost::configure`).
	#[must_use]
	pub fn new(
		plugins: Arc<PluginHost>,
		file: BTreeMap<String, PluginConfiguration>,
		store: Arc<SessionStore>,
		statuses: AgentStatuses,
	) -> Arc<Self> {
		return Arc::new_cyclic(|settings: &Weak<Self>| {
			let settings = settings.clone();

			let topic = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return settings.upgrade().map(|settings| return settings.snapshot());
			});

			return Self { plugins, file, store, statuses, changes: Mutex::new(()), topic };
		});
	}

	/// The topic `settings`.
	#[must_use]
	pub const fn topic(&self) -> &Topic {
		return &self.topic;
	}

	/// The settings of every plugin, and the sequence number of the topic
	/// that they reflect.
	#[must_use]
	pub fn list(&self) -> SettingListResult {
		let changes = self.lock();

		let plugins = self.plugins.plugins().map(describe).collect();
		let sequence = self.topic.latest_sequence();
		drop(changes);

		return SettingListResult { plugins, sequence };
	}

	/// Keeps the value of `parameters` for its setting, or forgets the value
	/// that the profile kept when it gives none, and returns the settings of
	/// the plugin. The next call of the plugin reads the new value, and the
	/// host detects the agents again in the background.
	///
	/// # Errors
	///
	/// Fails when no loaded plugin has the identifier, when the plugin has no
	/// setting with the key, when the configuration file sets the setting,
	/// when the value does not pass the setting's check, and when the database
	/// cannot be written.
	pub fn set(&self, parameters: &SettingSetParameters) -> Result<jade_protocol::PluginSettings, SettingFailure> {
		let SettingSetParameters { plugin: identifier, key, value } = parameters;

		let plugin = self
			.plugins
			.plugin(identifier.as_str())
			.ok_or_else(|| return SettingFailure::Rejected(PluginNotFound { plugin: identifier.clone() }.into()))?;

		let current = plugin.settings();

		let entry = current
			.all()
			.iter()
			.find(|entry| return entry.setting.key == *key)
			.ok_or_else(|| {
				return SettingFailure::Rejected(
					SettingNotFound { plugin: identifier.clone(), key: key.clone() }.into(),
				);
			})?;

		if entry.source == SettingSource::File {
			return Err(SettingFailure::Rejected(
				SettingSetInFile { plugin: identifier.clone(), key: key.clone() }.into(),
			));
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
				return SettingFailure::Rejected(
					SettingValueInvalid { plugin: identifier.clone(), key: key.clone(), problem }.into(),
				);
			})?;

		drop(current);

		let changes = self.lock();

		match &value {
			Some(value) => self.store.set_setting(identifier.as_str(), key, value)?,
			None => self.store.remove_setting(identifier.as_str(), key)?,
		}

		let stored = self.store.plugin_settings(identifier.as_str())?;
		let file = self.file.get(identifier.as_str());

		plugin.set_settings(PluginSettings::resolve(plugin.manifest(), file, Some(&stored)));

		let described = describe(plugin);
		self.topic.publish(encode(&Update::SettingsPlugin(described.clone())));
		drop(changes);

		// Detection follows the program and the settings, so the agents may show another state.
		let statuses = self.statuses.clone();

		tokio::spawn(async move {
			statuses.refresh().await;
		});

		return Ok(described);
	}

	fn snapshot(&self) -> Snapshot {
		let changes = self.lock();

		let plugins = self.plugins.plugins().map(describe).collect();
		let sequence = self.topic.latest_sequence();
		drop(changes);

		return Snapshot { sequence, payload: encode(&Update::SettingsSnapshot(SettingsSnapshot { plugins })) };
	}

	fn lock(&self) -> MutexGuard<'_, ()> {
		// The guard protects no data, only the order of writes and
		// publications.
		return self.changes.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

fn encode(update: &Update) -> Payload {
	// The numbers of the settings are finite, since `check` refuses the others,
	// and the rest are strings, booleans, lists and objects with string keys,
	// which serde_json always encodes.
	return Payload::new(update).expect("an update of the settings encodes as JSON");
}
