//! The model, the effort and the permission mode of a session, as
//! configuration options, and the models and the modes that Claude Code offers.

use jade_protocol::AgentModel;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionChoice;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ModelChoice;
use jade_protocol::SelectControl;
use serde::Deserialize;
use serde_json::Value;

/// The identifier of the option that picks the model.
pub const MODEL_OPTION: &str = "model";

/// The identifier of the option that picks the permission mode.
pub const PERMISSION_MODE_OPTION: &str = "permissionMode";

/// The identifier of the option that picks how much the model reasons, which
/// Claude Code calls its effort.
pub const EFFORT_OPTION: &str = "effort";

/// The modes that Jade offers, with what each one does. Claude Code reports no
/// list of its modes, only the one that holds, so they are written here, from
/// `claude --help` of 2.1.339 (T-0152). It has more of them, and
/// [`permission_modes`] adds the one that holds when it is not here.
const PERMISSION_MODES: [(&str, &str, &str); 3] = [
	("default", "Default", "Asks before it edits a file or runs a command."),
	("acceptEdits", "Accept edits", "Edits files without asking, and asks before it runs a command."),
	("plan", "Plan", "Plans and changes nothing."),
];

/// The mode in which Claude Code does everything without asking. A session gets
/// into it only when it starts in it, so Jade offers it only when the person
/// made it the default of Claude Code.
const UNRESTRICTED_MODE: &str = "bypassPermissions";

/// A model that Claude Code offers, as its answer to `initialize` lists it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
	value: String,
	display_name: Option<String>,
	description: Option<String>,
	#[serde(rename = "resolvedModel")]
	resolved: Option<String>,
	#[serde(default)]
	supported_effort_levels: Vec<String>,
}

impl Model {
	/// The model as the list of agents shows it (T-0078). Its efforts are the
	/// values that the effort of a session takes, and `default_effort` is its
	/// default when the model offers it (T-0088).
	pub fn describe(&self, default_effort: Option<&str>) -> AgentModel {
		let default_effort = default_effort
			.filter(|effort| return self.supported_effort_levels.iter().any(|level| return level == effort))
			.map(str::to_owned);

		return AgentModel {
			value: self.value.clone(),
			name: self.name(),
			description: self.description.clone(),
			efforts: self
				.supported_effort_levels
				.iter()
				.map(|level| return effort_choice(level))
				.collect(),
			default_effort,
		};
	}

	/// The name of the model for the person, or its value when Claude Code
	/// gives none.
	fn name(&self) -> String {
		return self.display_name.clone().unwrap_or_else(|| return self.value.clone());
	}
}

/// The models of an answer to `initialize`, in Claude Code's order. An answer
/// without a list that decodes has none.
pub fn read_models(response: &Value) -> Vec<Model> {
	return response
		.get("models")
		.cloned()
		.and_then(|models| return serde_json::from_value(models).ok())
		.unwrap_or_default();
}

/// The permission mode of an answer to `initialize`: the one that Claude Code
/// started in.
pub fn read_permission_mode(response: &Value) -> Option<String> {
	return response
		.get("current_permission_mode")
		.and_then(Value::as_str)
		.map(str::to_owned);
}

/// The permission modes that Jade offers, and `current` after them when it is
/// another one, so that the mode that holds always shows.
pub fn permission_modes(current: Option<&str>) -> Vec<ConfigurationOptionChoice> {
	let mut modes: Vec<ConfigurationOptionChoice> = PERMISSION_MODES
		.iter()
		.map(|(value, name, description)| {
			return ConfigurationOptionChoice {
				value: (*value).to_owned(),
				name: (*name).to_owned(),
				description: Some((*description).to_owned()),
				unrestricted: false,
			};
		})
		.collect();

	let other = current.filter(|current| return modes.iter().all(|mode| return mode.value != *current));

	modes.extend(other.map(other_mode));

	return modes;
}

/// A mode that Jade does not offer by itself. Of those, Jade can tell the person
/// about `bypassPermissions` only, and the others go by their value.
fn other_mode(value: &str) -> ConfigurationOptionChoice {
	if value == UNRESTRICTED_MODE {
		return ConfigurationOptionChoice {
			value: value.to_owned(),
			name: "Bypass permissions".to_owned(),
			description: Some("Edits files and runs commands without asking.".to_owned()),
			unrestricted: true,
		};
	}

	return ConfigurationOptionChoice {
		value: value.to_owned(),
		name: value.to_owned(),
		description: None,
		unrestricted: false,
	};
}

/// The effort of an answer to `get_settings`: the one that applies, from
/// `--effort`, from the person's settings, or else Claude Code's own. The
/// answer holds the person's variables and tokens too, which this leaves alone.
pub fn applied_effort(response: &Value) -> Option<String> {
	return Settings::deserialize(response)
		.ok()
		.and_then(|settings| return settings.applied.effort);
}

/// An effort level of Claude Code, as a choice for the person.
pub fn effort_choice(level: &str) -> ConfigurationOptionChoice {
	return ConfigurationOptionChoice {
		value: level.to_owned(),
		name: capitalize(level),
		description: None,
		unrestricted: false,
	};
}

fn capitalize(text: &str) -> String {
	let mut characters = text.chars();

	return characters
		.next()
		.map_or_else(String::new, |first| return first.to_uppercase().chain(characters).collect());
}

/// What the session knows about its model, its effort and its permission
/// mode. It knows nothing until Claude Code answers the `initialize` request.
#[derive(Debug, Default)]
pub struct Configuration {
	models: Vec<Model>,
	model: Option<String>,

	/// The model that the session started on, when the person picked one.
	picked_model: Option<String>,

	/// The effort, from `--effort` or from Claude Code's answer to
	/// `get_settings`.
	effort: Option<String>,

	permission_mode: Option<String>,
	known: bool,
}

/// The part of the answer to `get_settings` that the driver reads.
#[derive(Debug, Deserialize)]
struct Settings {
	applied: AppliedSettings,
}

#[derive(Debug, Deserialize)]
struct AppliedSettings {
	effort: Option<String>,
}

impl Configuration {
	/// Records the model and the effort that the session starts on.
	/// `initialize` shows the model as the current one when Claude Code lists
	/// it.
	pub fn start_on(&mut self, choice: &ModelChoice) {
		self.picked_model = Some(choice.model.clone());
		self.effort.clone_from(&choice.effort);
	}

	/// Whether the session knows its effort, which it learns from Claude Code
	/// when the person picked none.
	pub const fn knows_effort(&self) -> bool {
		return self.effort.is_some();
	}

	/// Reads the effort from the answer to `get_settings`. Returns whether it
	/// changed.
	pub fn read_settings(&mut self, response: &Value) -> bool {
		let effort = applied_effort(response);

		if effort.is_none() || effort == self.effort {
			return false;
		}

		self.effort = effort;

		return true;
	}

	/// Reads the answer to the `initialize` request.
	pub fn initialize(&mut self, response: &Value) {
		self.models = read_models(response);

		let current = self.picked_model.as_deref().unwrap_or("default");

		self.model = self
			.models
			.iter()
			.find(|model| return model.value == current)
			.or_else(|| return self.models.iter().find(|model| return model.value == "default"))
			.or_else(|| return self.models.first())
			.map(|model| return model.value.clone());

		self.permission_mode = read_permission_mode(response);

		self.known = true;
	}

	/// The model that the `init` frame names, as its full name. Returns whether
	/// the current choice changed, because it named another model.
	pub fn follow_model(&mut self, resolved: &str) -> bool {
		let current = self
			.models
			.iter()
			.find(|model| return Some(&model.value) == self.model.as_ref());

		if current.is_some_and(|model| return model.resolved.as_deref() == Some(resolved)) {
			return false;
		}

		let Some(other) = self
			.models
			.iter()
			.find(|model| return model.resolved.as_deref() == Some(resolved))
		else {
			return false;
		};

		self.model = Some(other.value.clone());

		return true;
	}

	/// Records the permission mode that Claude Code reports. Returns whether it
	/// changed.
	pub fn follow_permission_mode(&mut self, mode: &str) -> bool {
		if !self.known || self.permission_mode.as_deref() == Some(mode) {
			return false;
		}

		self.permission_mode = Some(mode.to_owned());

		return true;
	}

	/// Records a value that Claude Code accepted for an option.
	pub fn accept(&mut self, option: &str, value: &str) {
		match option {
			MODEL_OPTION => self.model = Some(value.to_owned()),
			EFFORT_OPTION => self.effort = Some(value.to_owned()),
			PERMISSION_MODE_OPTION => self.permission_mode = Some(value.to_owned()),
			_ => {}
		}
	}

	/// The options, or nothing before Claude Code answered `initialize`.
	pub fn options(&self) -> Option<Vec<ConfigurationOption>> {
		if !self.known {
			return None;
		}

		let mut options = Vec::with_capacity(3);

		if let Some(current) = &self.model {
			let choices = self
				.models
				.iter()
				.map(|model| {
					return ConfigurationOptionChoice {
						value: model.value.clone(),
						name: model.name(),
						description: model.description.clone(),
						unrestricted: false,
					};
				})
				.collect();

			options.push(option(MODEL_OPTION, "Model", ConfigurationOptionCategory::Model, current, choices));
		}

		if let Some(effort) = self.effort_option() {
			options.push(effort);
		}

		if let Some(current) = &self.permission_mode {
			options.push(option(
				PERMISSION_MODE_OPTION,
				"Permission mode",
				ConfigurationOptionCategory::Mode,
				current,
				permission_modes(Some(current)),
			));
		}

		return Some(options);
	}

	/// The effort, with the levels of the current model, once both are known
	/// and the model has levels. An effort that the model does not list is
	/// added, so that the option shows the value that holds.
	fn effort_option(&self) -> Option<ConfigurationOption> {
		let current = self.effort.as_ref()?;
		let model = self
			.models
			.iter()
			.find(|model| return Some(&model.value) == self.model.as_ref())?;

		if model.supported_effort_levels.is_empty() {
			return None;
		}

		let mut choices: Vec<ConfigurationOptionChoice> = model
			.supported_effort_levels
			.iter()
			.map(|level| return effort_choice(level))
			.collect();

		if choices.iter().all(|choice| return choice.value != *current) {
			choices.push(effort_choice(current));
		}

		return Some(option(EFFORT_OPTION, "Effort", ConfigurationOptionCategory::ThinkingLevel, current, choices));
	}
}

fn option(
	identifier: &str,
	name: &str,
	category: ConfigurationOptionCategory,
	current: &str,
	choices: Vec<ConfigurationOptionChoice>,
) -> ConfigurationOption {
	return ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new(identifier),
		name: name.to_owned(),
		description: None,
		category,
		control: ConfigurationOptionControl::Select(SelectControl { current_value: current.to_owned(), choices }),
	};
}
