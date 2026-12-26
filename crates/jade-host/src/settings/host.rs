use crate::configuration::DEFAULT_STARTED_AT_ONCE;
use crate::configuration::DEFAULT_WAKES_IN_A_ROW;
use crate::configuration::MAXIMUM_STARTED_AT_ONCE;
use crate::configuration::MAXIMUM_WAKES_IN_A_ROW;
use crate::configuration::SessionsConfiguration;
use crate::plugin::PluginSettings;
use crate::plugin::Setting;
use crate::plugin::SettingKind;
use crate::plugin::SettingValue;
use jade_protocol::HOST_SETTINGS;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;

/// The key of the limit of started sessions, as the configuration file writes it.
const STARTED_AT_ONCE: &str = "sessions.started_at_once";

/// The key of the limit of wakes, as the configuration file writes it.
const WAKES_IN_A_ROW: &str = "sessions.wakes_in_a_row";

/// The settings of the host itself (T-0200). A value of the configuration file
/// wins over the one that a client set, which the database of the profile keeps,
/// as for the settings of a plugin.
pub struct HostSettings {
	/// The values of the configuration file, by key.
	file: BTreeMap<String, toml::Value>,

	current: RwLock<Arc<PluginSettings>>,
}

impl HostSettings {
	/// The settings with the values of `configuration`, or else of `stored`, those
	/// that the profile keeps for [`HOST_SETTINGS`].
	#[must_use]
	pub fn new(configuration: &SessionsConfiguration, stored: &BTreeMap<String, toml::Value>) -> Arc<Self> {
		let file = [(STARTED_AT_ONCE, configuration.started_at_once), (WAKES_IN_A_ROW, configuration.wakes_in_a_row)]
			.into_iter()
			.filter_map(|(key, value)| return Some((key.to_owned(), integer(value?))))
			.collect();

		let current = RwLock::new(Arc::new(resolve(&file, stored)));

		return Arc::new(Self { file, current });
	}

	/// How many sessions that agents started have a turn at the same time (D-0160).
	/// With 0, no agent starts another.
	#[must_use]
	pub fn started_at_once(&self) -> u64 {
		return self.integer(STARTED_AT_ONCE).unwrap_or(DEFAULT_STARTED_AT_ONCE);
	}

	/// How many times in a row other sessions wake an agent without a word of the
	/// person, before it pauses (T-0200). At least 1.
	#[must_use]
	pub fn wakes_in_a_row(&self) -> u64 {
		return self.integer(WAKES_IN_A_ROW).unwrap_or(DEFAULT_WAKES_IN_A_ROW);
	}

	/// The value of a setting that is an integer. It is there and within its limits,
	/// because `resolve` made it.
	fn integer(&self, key: &str) -> Option<u64> {
		return match self.current().entry(key)?.value {
			SettingValue::Integer(value) => u64::try_from(value).ok(),
			_ => None,
		};
	}

	pub(super) fn current(&self) -> Arc<PluginSettings> {
		// A write replaces the `Arc` whole, so a panic leaves it usable.
		return Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner));
	}

	/// Takes the values that the profile keeps now.
	pub(crate) fn update(&self, stored: &BTreeMap<String, toml::Value>) {
		let settings = Arc::new(resolve(&self.file, stored));

		*self.current.write().unwrap_or_else(PoisonError::into_inner) = settings;
	}
}

fn resolve(file: &BTreeMap<String, toml::Value>, stored: &BTreeMap<String, toml::Value>) -> PluginSettings {
	let started_at_once = Setting {
		key: STARTED_AT_ONCE.to_owned(),
		title: "Sessions that agents start".to_owned(),
		description:
			"How many of them work at the same time. One that waits for you does not count. With 0, no agent starts another."
				.to_owned(),
		kind: SettingKind::Integer { minimum: Some(0), maximum: Some(limit(MAXIMUM_STARTED_AT_ONCE)) },
		default: SettingValue::Integer(limit(DEFAULT_STARTED_AT_ONCE)),
	};

	let wakes_in_a_row = Setting {
		key: WAKES_IN_A_ROW.to_owned(),
		title: "Wakes without you".to_owned(),
		description:
			"How many times in a row reports and messages of other sessions wake an agent without a word of you. It then pauses until you let it go on."
				.to_owned(),
		kind: SettingKind::Integer { minimum: Some(1), maximum: Some(limit(MAXIMUM_WAKES_IN_A_ROW)) },
		default: SettingValue::Integer(limit(DEFAULT_WAKES_IN_A_ROW)),
	};

	return PluginSettings::resolve_all(HOST_SETTINGS, 0, vec![started_at_once, wakes_in_a_row], file, stored);
}

fn integer(sessions: u64) -> toml::Value {
	return toml::Value::Integer(limit(sessions));
}

fn limit(sessions: u64) -> i64 {
	return i64::try_from(sessions).unwrap_or(i64::MAX);
}
