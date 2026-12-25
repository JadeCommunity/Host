use super::database::SessionStore;
use super::error::StoreError;
use rusqlite::params;
use std::collections::BTreeMap;

/// The values of plugin settings that a profile keeps, by plugin and then by
/// key, before the host checks them against the manifests.
pub type StoredSettings = BTreeMap<String, BTreeMap<String, toml::Value>>;

impl SessionStore {
	/// The values of plugin settings that the profile keeps, by plugin and by
	/// key (D-0102). The host checks them when it resolves the settings.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read or holds JSON that does not
	/// decode.
	pub fn settings(&self) -> Result<StoredSettings, StoreError> {
		let connection = self.lock();

		let mut statement = connection.prepare_cached("SELECT plugin, key, value FROM settings")?;

		let rows = statement
			.query_map([], |row| return Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get(2)?)))?
			.collect::<Result<Vec<(String, String, String)>, rusqlite::Error>>()?;

		drop(statement);
		drop(connection);

		let mut settings = StoredSettings::new();

		for (plugin, key, value) in rows {
			settings.entry(plugin).or_default().insert(key, serde_json::from_str(&value)?);
		}

		return Ok(settings);
	}

	/// The values of the settings of `plugin` that the profile keeps, by key.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read or holds JSON that does not
	/// decode.
	pub fn plugin_settings(&self, plugin: &str) -> Result<BTreeMap<String, toml::Value>, StoreError> {
		let connection = self.lock();

		let mut statement = connection.prepare_cached("SELECT key, value FROM settings WHERE plugin = ?1")?;

		let rows = statement
			.query_map([plugin], |row| return Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
			.collect::<Result<Vec<(String, String)>, rusqlite::Error>>()?;

		drop(statement);
		drop(connection);

		return rows
			.into_iter()
			.map(|(key, value)| return Ok((key, serde_json::from_str(&value)?)))
			.collect();
	}

	/// Keeps `value` for the setting `key` of `plugin`, in place of the one the
	/// profile kept.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn set_setting(&self, plugin: &str, key: &str, value: &toml::Value) -> Result<(), StoreError> {
		self.execute(
			"INSERT OR REPLACE INTO settings (plugin, key, value) VALUES (?1, ?2, ?3)",
			params![plugin, key, serde_json::to_string(value)?],
		)?;

		return Ok(());
	}

	/// Forgets the value of the setting `key` of `plugin`, when the profile
	/// keeps one.
	///
	/// # Errors
	///
	/// Fails when the database cannot be written.
	pub fn remove_setting(&self, plugin: &str, key: &str) -> Result<(), StoreError> {
		self.execute("DELETE FROM settings WHERE plugin = ?1 AND key = ?2", params![plugin, key])?;

		return Ok(());
	}
}
