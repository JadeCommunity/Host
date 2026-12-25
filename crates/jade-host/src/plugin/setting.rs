use crate::configuration::is_valid_variable_name;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use thiserror::Error;

/// The key of the standard setting that holds the program of an agent.
pub const PROGRAM_KEY: &str = "program";

/// The key of the standard setting that holds the arguments of an agent.
pub const ARGUMENTS_KEY: &str = "arguments";

/// The key of the standard setting that holds the variables of an agent.
pub const ENVIRONMENT_KEY: &str = "environment";

/// The keys of the standard settings of an agent. A plugin cannot declare a
/// setting with one of them (D-0085).
pub const RESERVED_SETTING_KEYS: [&str; 3] = [PROGRAM_KEY, ARGUMENTS_KEY, ENVIRONMENT_KEY];

/// A setting that a plugin declares in its manifest, as data (D-0085).
///
/// Clients build a form from the declaration. The plugin's code does not read
/// the file: the host gives it the value.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Declaration")]
pub struct Setting {
	/// Name of the setting in the configuration file. It uses ASCII letters and
	/// digits, `_` and `-`.
	pub key: String,

	/// Name shown to the person.
	pub title: String,

	/// What the setting does. Empty when the manifest has none.
	pub description: String,

	/// The type of the value, and the limits on it.
	pub kind: SettingKind,

	/// The value when the file says nothing, or says something that is not
	/// valid. It always passes the check of `kind`.
	pub default: SettingValue,
}

/// The type of a setting and the limits on its values.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
	/// A text. With `choices`, the value is one of them and the setting is a
	/// choice.
	Text { choices: Vec<Choice> },

	/// A number, between `minimum` and `maximum` when they are set.
	Number { minimum: Option<f64>, maximum: Option<f64> },

	/// An integer, between `minimum` and `maximum` when they are set.
	Integer { minimum: Option<i64>, maximum: Option<i64> },

	/// True or false.
	Boolean,

	/// The program of an agent: a text that is not empty. Only the host has
	/// this kind, for a standard setting (D-0085).
	Program,

	/// Arguments of an agent: a list of texts. Only the host has this kind.
	Arguments,

	/// Variables of an agent: a table of texts whose keys are names of
	/// variables. Only the host has this kind.
	Variables,
}

/// One allowed value of a choice, with the label that clients show for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
	/// The value that the configuration file holds.
	pub value: String,

	/// Name shown to the person.
	pub label: String,
}

/// The value of a setting.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
	/// The value of a text, and of a program.
	Text(String),
	Number(f64),
	Integer(i64),
	Boolean(bool),
	Arguments(Vec<String>),
	Variables(BTreeMap<String, String>),
}

impl fmt::Display for SettingValue {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return match self {
			Self::Text(text) => write!(formatter, "{text:?}"),
			Self::Number(number) => write!(formatter, "{number}"),
			Self::Integer(integer) => write!(formatter, "{integer}"),
			Self::Boolean(boolean) => write!(formatter, "{boolean}"),
			Self::Arguments(arguments) => write!(formatter, "{arguments:?}"),
			Self::Variables(variables) => write!(formatter, "{variables:?}"),
		};
	}
}

impl SettingKind {
	/// The name of the type in messages. For the kinds that a plugin can
	/// declare, it is the name in `plugin.toml`.
	#[must_use]
	pub const fn name(&self) -> &'static str {
		return match self {
			Self::Text { .. } | Self::Program => "text",
			Self::Number { .. } => "number",
			Self::Integer { .. } => "integer",
			Self::Boolean => "boolean",
			Self::Arguments => "list of texts",
			Self::Variables => "table of texts",
		};
	}

	/// Whether only the host has this kind, for the standard settings of an
	/// agent. A manifest cannot declare it (D-0085).
	#[must_use]
	pub const fn is_host_only(&self) -> bool {
		return matches!(self, Self::Program | Self::Arguments | Self::Variables);
	}

	/// Checks a value from the configuration file or from a manifest.
	///
	/// A number accepts a TOML integer too, as TOML writes `5` for the number 5.
	///
	/// # Errors
	///
	/// Returns the reason when the value has another type, is outside the
	/// limits, is not one of the choices, or is an empty program, an argument
	/// that is not a text, or a variable whose name or value is not valid.
	pub fn check(&self, value: &toml::Value) -> Result<SettingValue, String> {
		return match (self, value) {
			(Self::Text { choices }, toml::Value::String(text)) => {
				if !choices.is_empty() && choices.iter().all(|choice| return choice.value != *text) {
					let allowed: Vec<&str> = choices.iter().map(|choice| return choice.value.as_str()).collect();

					return Err(format!("{text:?} is not one of the choices: {}", allowed.join(", ")));
				}

				Ok(SettingValue::Text(text.clone()))
			}
			(Self::Number { minimum, maximum }, toml::Value::Float(number)) => {
				check_number(*number, *minimum, *maximum)
			}
			(Self::Number { minimum, maximum }, toml::Value::Integer(integer)) => {
				check_number(integer_as_number(*integer), *minimum, *maximum)
			}
			(Self::Integer { minimum, maximum }, toml::Value::Integer(integer)) => {
				check_range(integer, *minimum, *maximum)?;

				Ok(SettingValue::Integer(*integer))
			}
			(Self::Boolean, toml::Value::Boolean(boolean)) => Ok(SettingValue::Boolean(*boolean)),
			(Self::Program, toml::Value::String(program)) => {
				if program.trim().is_empty() {
					return Err("the program cannot be empty".to_owned());
				}

				Ok(SettingValue::Text(program.clone()))
			}
			(Self::Arguments, toml::Value::Array(arguments)) => arguments
				.iter()
				.map(|argument| return argument.as_str().map(str::to_owned))
				.collect::<Option<_>>()
				.map(SettingValue::Arguments)
				.ok_or_else(|| return "every argument must be a text".to_owned()),
			(Self::Variables, toml::Value::Table(table)) => check_variables(table),
			(kind, other) => Err(format!("expected a {}, found a {}", kind.name(), other.type_str())),
		};
	}
}

fn check_variables(table: &toml::Table) -> Result<SettingValue, String> {
	let mut variables = BTreeMap::new();

	for (name, value) in table {
		if !is_valid_variable_name(name) {
			return Err(format!("{name:?} cannot be the name of a variable"));
		}

		let value = value
			.as_str()
			.ok_or_else(|| return format!("the variable {name} must be a text"))?;

		variables.insert(name.clone(), value.to_owned());
	}

	return Ok(SettingValue::Variables(variables));
}

fn check_number(number: f64, minimum: Option<f64>, maximum: Option<f64>) -> Result<SettingValue, String> {
	if !number.is_finite() {
		return Err("a number must be finite".to_owned());
	}

	check_range(&number, minimum, maximum)?;

	return Ok(SettingValue::Number(number));
}

fn check_range<T>(value: &T, minimum: Option<T>, maximum: Option<T>) -> Result<(), String>
where
	T: PartialOrd + fmt::Display,
{
	if let Some(minimum) = minimum.filter(|minimum| return *value < *minimum) {
		return Err(format!("{value} is below the minimum {minimum}"));
	}

	if let Some(maximum) = maximum.filter(|maximum| return *value > *maximum) {
		return Err(format!("{value} is above the maximum {maximum}"));
	}

	return Ok(());
}

// An integer above 2^53 loses its last digits as a number. A setting of type number does not need them.
#[expect(clippy::cast_precision_loss)]
const fn integer_as_number(integer: i64) -> f64 {
	return integer as f64;
}

/// A declaration of a setting that cannot be used.
#[derive(Debug, Error)]
#[error("the setting {key:?}: {reason}")]
pub struct SettingError {
	key: String,
	reason: String,
}

/// The type names of `plugin.toml`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TypeName {
	Text,
	Number,
	Integer,
	Boolean,
}

/// A setting as `plugin.toml` writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
	key: String,
	title: String,
	#[serde(default)]
	description: String,
	#[serde(rename = "type")]
	type_name: TypeName,
	default: toml::Value,
	minimum: Option<toml::Value>,
	maximum: Option<toml::Value>,
	#[serde(default)]
	choices: Vec<Choice>,
}

impl TryFrom<Declaration> for Setting {
	type Error = SettingError;

	fn try_from(declaration: Declaration) -> Result<Self, SettingError> {
		let key = declaration.key.clone();

		return check_declaration(declaration).map_err(|reason| return SettingError { key, reason });
	}
}

/// Makes a setting of its declaration, or says why the declaration cannot be
/// used.
fn check_declaration(declaration: Declaration) -> Result<Setting, String> {
	let Declaration { key, title, description, type_name, default, minimum, maximum, choices } = declaration;

	let valid_key = !key.is_empty()
		&& key
			.chars()
			.all(|character| return character.is_ascii_alphanumeric() || character == '_' || character == '-');

	if !valid_key {
		return Err("a key has ASCII letters, digits, '_' and '-', and at least one character".to_owned());
	}

	if RESERVED_SETTING_KEYS.contains(&key.as_str()) {
		return Err(format!(
			"the key {key} is reserved for the standard settings of an agent, which are {}",
			RESERVED_SETTING_KEYS.join(", ")
		));
	}

	if title.trim().is_empty() {
		return Err("the title cannot be empty".to_owned());
	}

	let has_limits = minimum.is_some() || maximum.is_some();
	let numeric = matches!(type_name, TypeName::Number | TypeName::Integer);

	if has_limits && !numeric {
		return Err("only a number or an integer has a minimum and a maximum".to_owned());
	}

	if !choices.is_empty() && !matches!(type_name, TypeName::Text) {
		return Err("only a text has choices".to_owned());
	}

	let kind = match type_name {
		TypeName::Text => SettingKind::Text { choices: checked_choices(choices)? },
		TypeName::Boolean => SettingKind::Boolean,
		TypeName::Number => SettingKind::Number {
			minimum: limit(minimum.as_ref(), "minimum", "a finite number", number_limit)?,
			maximum: limit(maximum.as_ref(), "maximum", "a finite number", number_limit)?,
		},
		TypeName::Integer => SettingKind::Integer {
			minimum: limit(minimum.as_ref(), "minimum", "an integer", toml::Value::as_integer)?,
			maximum: limit(maximum.as_ref(), "maximum", "an integer", toml::Value::as_integer)?,
		},
	};

	let ordered = match &kind {
		SettingKind::Number { minimum: Some(minimum), maximum: Some(maximum) } => minimum <= maximum,
		SettingKind::Integer { minimum: Some(minimum), maximum: Some(maximum) } => minimum <= maximum,
		_ => true,
	};

	if !ordered {
		return Err("the minimum is above the maximum".to_owned());
	}

	let default = kind
		.check(&default)
		.map_err(|reason| return format!("the default is not valid: {reason}"))?;

	return Ok(Setting { key, title, description, kind, default });
}

fn checked_choices(choices: Vec<Choice>) -> Result<Vec<Choice>, String> {
	let mut values = BTreeSet::new();

	for choice in &choices {
		if choice.value.is_empty() || choice.label.trim().is_empty() {
			return Err("a choice needs a value and a label".to_owned());
		}

		if !values.insert(choice.value.as_str()) {
			return Err(format!("the choice {:?} is used twice", choice.value));
		}
	}

	return Ok(choices);
}

fn limit<T>(
	value: Option<&toml::Value>,
	name: &str,
	expected: &str,
	convert: fn(&toml::Value) -> Option<T>,
) -> Result<Option<T>, String> {
	let Some(value) = value else {
		return Ok(None);
	};

	return convert(value)
		.map(Some)
		.ok_or_else(|| return format!("the {name} must be {expected}"));
}

const fn number_limit(value: &toml::Value) -> Option<f64> {
	return match value {
		toml::Value::Float(number) if number.is_finite() => Some(*number),
		toml::Value::Integer(integer) => Some(integer_as_number(*integer)),
		_ => None,
	};
}
