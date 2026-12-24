use super::record::Model;
use jade_protocol::AgentModel;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionChoice;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::SelectControl;
use std::collections::BTreeMap;

/// The identifier of the configuration option for the model.
pub const MODEL_OPTION: &str = "model";

/// The identifier of the configuration option for the thinking level.
pub const THINKING_LEVEL_OPTION: &str = "thinkingLevel";

/// The provider that Pi reports in place of a model when it has none.
const NO_PROVIDER: &str = "unknown";

/// What Pi told the driver about the model and the thinking level.
#[derive(Debug, Default)]
pub struct Configuration {
	model: Option<Model>,
	models: Option<Vec<Model>>,
	levels: Option<Vec<String>>,
	thinking_level: Option<String>,
}

impl Configuration {
	/// Takes the model and the thinking level of `get_state`. Pi reports a
	/// placeholder model when no model provider is set up, and that is no model.
	pub fn set_state(&mut self, model: Option<Model>, thinking_level: Option<String>) {
		self.model = model.filter(|model| return model.provider != NO_PROVIDER);
		self.thinking_level = thinking_level;
	}

	pub fn set_model(&mut self, model: Model) {
		self.model = Some(model);
	}

	pub fn set_models(&mut self, models: Vec<Model>) {
		self.models = Some(models);
	}

	pub fn set_levels(&mut self, levels: Vec<String>) {
		self.levels = Some(levels);
	}

	pub fn set_thinking_level(&mut self, level: String) {
		self.thinking_level = Some(level);
	}

	/// The tokens that the context of the current model holds at most.
	pub fn context_window(&self) -> Option<u64> {
		return self.model.as_ref().and_then(|model| return model.context_window);
	}

	/// The model that a choice value names. A value that no available model
	/// has is split at its first slash, since a provider has none.
	pub fn find_model(&self, value: &str) -> Option<Model> {
		let known = self.models.iter().flatten().find(|model| return model.choice_value() == value);

		if let Some(model) = known {
			return Some(model.clone());
		}

		let (provider, id) = value.split_once('/')?;

		return Some(Model {
			id: id.to_owned(),
			provider: provider.to_owned(),
			name: String::new(),
			context_window: None,
			reasoning: false,
			thinking_level_map: BTreeMap::new(),
		});
	}

	/// The options of the session, once Pi told the driver the model and the
	/// models it can use. The thinking level comes with them when the model
	/// has more than one.
	pub fn options(&self) -> Option<Vec<ConfigurationOption>> {
		let current = self.model.as_ref()?;
		let models = self.models.as_deref().filter(|models| return !models.is_empty())?;

		let mut options = vec![model_option(current, models)];

		if let (Some(levels), Some(level)) = (&self.levels, &self.thinking_level)
			&& levels.len() > 1
		{
			options.push(thinking_level_option(level, levels));
		}

		return Some(options);
	}
}

fn model_option(current: &Model, models: &[Model]) -> ConfigurationOption {
	let mut choices: Vec<ConfigurationOptionChoice> = models.iter().map(model_choice).collect();

	// Pi can run a model that its list does not hold, such as one a session file names.
	if !models.iter().any(|model| return model.choice_value() == current.choice_value()) {
		choices.insert(0, model_choice(current));
	}

	return ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new(MODEL_OPTION),
		name: "Model".to_owned(),
		description: None,
		category: ConfigurationOptionCategory::Model,
		control: ConfigurationOptionControl::Select(SelectControl { current_value: current.choice_value(), choices }),
	};
}

/// A model as the list of agents shows it (T-0078). Its efforts are the
/// thinking levels that a session offers for it, and none when the session
/// would show no thinking level, as for a model that does not reason.
/// `default_level` is its default effort when it offers that level (T-0088).
pub fn agent_model(model: &Model, default_level: Option<&str>) -> AgentModel {
	let choice = model_choice(model);
	let levels = model.thinking_levels();

	let mut efforts = Vec::new();

	if levels.len() > 1 {
		efforts.extend(levels.into_iter().map(level_choice));
	}

	let default_effort = default_level
		.filter(|level| return efforts.iter().any(|effort| return effort.value == *level))
		.map(str::to_owned);

	return AgentModel {
		value: choice.value,
		name: choice.name,
		description: choice.description,
		efforts,
		default_effort,
	};
}

fn model_choice(model: &Model) -> ConfigurationOptionChoice {
	let name = Some(&model.name)
		.filter(|name| return !name.is_empty())
		.unwrap_or(&model.id)
		.clone();

	return ConfigurationOptionChoice {
		value: model.choice_value(),
		name,
		description: Some(model.provider.clone()),
		unrestricted: false,
	};
}

fn level_choice(level: &str) -> ConfigurationOptionChoice {
	return ConfigurationOptionChoice {
		value: level.to_owned(),
		name: capitalize(level),
		description: None,
		unrestricted: false,
	};
}

fn thinking_level_option(current: &str, levels: &[String]) -> ConfigurationOption {
	let choices = levels.iter().map(|level| return level_choice(level)).collect();

	return ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new(THINKING_LEVEL_OPTION),
		name: "Thinking level".to_owned(),
		description: None,
		category: ConfigurationOptionCategory::ThinkingLevel,
		control: ConfigurationOptionControl::Select(SelectControl { current_value: current.to_owned(), choices }),
	};
}

fn capitalize(text: &str) -> String {
	let mut characters = text.chars();

	return characters
		.next()
		.map_or_else(String::new, |first| return first.to_uppercase().chain(characters).collect());
}
