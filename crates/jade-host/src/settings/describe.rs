use super::host::HostSettings;
use crate::plugin::Plugin;
use crate::plugin::PluginOrigin;
use crate::plugin::PluginSettings;
use crate::plugin::Setting;
use crate::plugin::SettingEntry;
use crate::plugin::SettingKind;
use crate::plugin::SettingValue;
use crate::plugin::SettingsProblem;
use jade_protocol::ArgumentsSettingControl;
use jade_protocol::BooleanSettingControl;
use jade_protocol::HOST_SETTINGS;
use jade_protocol::IntegerSettingControl;
use jade_protocol::NumberSettingControl;
use jade_protocol::PluginIdentifier;
use jade_protocol::SettingChoice;
use jade_protocol::SettingControl;
use jade_protocol::TextSettingControl;
use jade_protocol::VariablesSettingControl;

/// The settings of `plugin` as they are now, as clients receive them.
pub(super) fn describe(plugin: &Plugin) -> jade_protocol::PluginSettings {
	let manifest = plugin.manifest();

	return jade_protocol::PluginSettings {
		plugin: PluginIdentifier::new(manifest.identifier.as_str()),
		version: manifest.version.to_string(),
		built_in: matches!(plugin.origin(), PluginOrigin::Embedded(_)),
		settings: describe_all(&plugin.settings()),
		switch: Some(plugin.settings().switch().clone()),
	};
}

/// The settings of the host as they are now, as clients receive them.
pub(super) fn describe_host(host: &HostSettings) -> jade_protocol::PluginSettings {
	return jade_protocol::PluginSettings {
		plugin: PluginIdentifier::new(HOST_SETTINGS),
		version: env!("CARGO_PKG_VERSION").to_owned(),
		built_in: true,
		settings: describe_all(&host.current()),
		switch: None,
	};
}

fn describe_all(settings: &PluginSettings) -> Vec<jade_protocol::Setting> {
	return settings
		.all()
		.iter()
		.filter_map(|entry| return describe_setting(settings, entry))
		.collect();
}

/// The value of a setting from a client, as the configuration file would hold
/// it, so that the setting checks it as it checks a value of the file.
///
/// # Errors
///
/// Returns the reason when the value has a type that this host does not know.
pub(super) fn to_toml(value: &jade_protocol::SettingValue) -> Result<toml::Value, String> {
	use jade_protocol::SettingValue as Value;

	return match value {
		Value::Text(text) => Ok(toml::Value::String(text.value.clone())),
		Value::Number(number) => Ok(toml::Value::Float(number.value)),
		Value::Integer(integer) => Ok(toml::Value::Integer(integer.value)),
		Value::Boolean(boolean) => Ok(toml::Value::Boolean(boolean.value)),
		Value::Arguments(arguments) => {
			Ok(toml::Value::Array(arguments.value.iter().cloned().map(toml::Value::String).collect()))
		}
		Value::Variables(variables) => Ok(toml::Value::Table(
			variables
				.value
				.iter()
				.map(|(name, value)| return (name.clone(), toml::Value::String(value.clone())))
				.collect(),
		)),
		Value::Unknown(unknown) => Err(format!("this host does not know values of the type {}", unknown.tag)),
	};
}

fn describe_setting(settings: &PluginSettings, entry: &SettingEntry) -> Option<jade_protocol::Setting> {
	let SettingEntry { setting, value, source } = entry;

	return Some(jade_protocol::Setting {
		key: setting.key.clone(),
		title: setting.title.clone(),
		description: Some(setting.description.clone()).filter(|description| return !description.is_empty()),
		source: source.clone(),
		control: control(setting, value)?,
		problem: problem(settings, &setting.key),
	});
}

/// How a client changes `setting`, whose value is `value`. `check` gives
/// every value and every default the type of the kind of its setting, so a
/// setting whose value has another type cannot exist. It would be left out.
fn control(setting: &Setting, value: &SettingValue) -> Option<SettingControl> {
	let control = match (&setting.kind, value, &setting.default) {
		(SettingKind::Text { choices }, SettingValue::Text(value), SettingValue::Text(default)) => {
			SettingControl::Text(TextSettingControl {
				value: value.clone(),
				default: default.clone(),
				choices: choices
					.iter()
					.map(|choice| return SettingChoice { value: choice.value.clone(), label: choice.label.clone() })
					.collect(),
			})
		}
		(SettingKind::Program, SettingValue::Text(value), SettingValue::Text(default)) => {
			SettingControl::Text(TextSettingControl {
				value: value.clone(),
				default: default.clone(),
				choices: Vec::new(),
			})
		}
		(SettingKind::Number { minimum, maximum }, SettingValue::Number(value), SettingValue::Number(default)) => {
			SettingControl::Number(NumberSettingControl {
				value: *value,
				default: *default,
				minimum: *minimum,
				maximum: *maximum,
			})
		}
		(SettingKind::Integer { minimum, maximum }, SettingValue::Integer(value), SettingValue::Integer(default)) => {
			SettingControl::Integer(IntegerSettingControl {
				value: *value,
				default: *default,
				minimum: *minimum,
				maximum: *maximum,
			})
		}
		(SettingKind::Boolean, SettingValue::Boolean(value), SettingValue::Boolean(default)) => {
			SettingControl::Boolean(BooleanSettingControl { value: *value, default: *default })
		}
		(SettingKind::Arguments, SettingValue::Arguments(value), _) => {
			SettingControl::Arguments(ArgumentsSettingControl { value: value.clone() })
		}
		(SettingKind::Variables, SettingValue::Variables(value), _) => {
			SettingControl::Variables(VariablesSettingControl { value: value.clone() })
		}
		_ => return None,
	};

	return Some(control);
}

/// Why the value that the file sets, or that the host keeps, for `key` is
/// not valid.
fn problem(settings: &PluginSettings, key: &str) -> Option<String> {
	return settings.problems().iter().find_map(|problem| {
		return match problem {
			SettingsProblem::InvalidValue { key: invalid, reason, .. }
			| SettingsProblem::InvalidStoredValue { key: invalid, reason, .. }
				if invalid == key =>
			{
				Some(reason.clone())
			}
			_ => None,
		};
	});
}
