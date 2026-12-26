//! The effort that a person picks together with a model (T-0237).
//!
//! The levels of effort belong to a model, and a driver gives the option for them
//! only once the agent runs on that model. So the host asks for the model, waits for
//! the options that show it, and asks for the effort then. The pick is over when the
//! options show the effort.
//!
//! Nothing says for sure that this will not happen. A driver gives the options of
//! before again when the agent refused a change, and also when something else came in
//! between. It can give a new model before its levels. So such options only make the
//! host doubt, and it gives up when nothing better follows within a moment.

use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::SelectControl;
use jade_protocol::SessionSetConfigurationOptionError;
use tokio::sync::oneshot;
use tokio::time::Instant;

/// A model and an effort that a person picked at once, until the agent runs with
/// both.
pub(super) struct EffortPick {
	pub model: String,
	pub effort: String,
	pub step: Step,

	/// Until when an agent that rests has to say more.
	pub waits_until: Option<Instant>,

	/// Until when something better has to follow options that made the host doubt.
	pub doubts_until: Option<Instant>,

	/// Tells the client that picked how it ended.
	pub reply: oneshot::Sender<Result<(), SessionSetConfigurationOptionError>>,
}

impl EffortPick {
	/// When the host gives up.
	pub(super) fn ends_at(&self) -> Option<Instant> {
		return [self.waits_until, self.doubts_until].into_iter().flatten().min();
	}
}

/// How far a pick came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
	/// The agent was asked for the model.
	Model,

	/// The agent runs on the model, and nobody asked it for the effort yet. This
	/// option sets it.
	ReadyForEffort(ConfigurationOptionIdentifier),

	/// The agent was asked for the effort.
	Effort,
}

/// What the options of a session say about a pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reading {
	/// Nothing yet.
	Open,

	/// The agent runs on the model, and this option sets the effort.
	OnModel(ConfigurationOptionIdentifier),

	/// The session runs with the model and the effort.
	Set,

	/// The agent refused, or the model does not have the effort, as far as these
	/// options say.
	Doubtful,
}

/// Reads what `options` say about a pick of `model` with `effort`. `repeated`
/// says that the driver gave the options of before again.
pub(super) fn read(
	step: &Step,
	(model, effort): (&str, &str),
	options: &[ConfigurationOption],
	repeated: bool,
) -> Reading {
	let open = if repeated { Reading::Doubtful } else { Reading::Open };

	if select(options, &ConfigurationOptionCategory::Model).is_none_or(|(_, shown)| return shown.current_value != model)
	{
		return open;
	}

	let Some((option, levels)) = select(options, &ConfigurationOptionCategory::ThinkingLevel) else {
		return Reading::Doubtful;
	};

	if levels.current_value == effort {
		return Reading::Set;
	}

	if *step == Step::Effort {
		return open;
	}

	if levels.choices.iter().any(|level| return level.value == effort) {
		return Reading::OnModel(option.clone());
	}

	return Reading::Doubtful;
}

/// The first option of `category` that offers choices.
fn select<'a>(
	options: &'a [ConfigurationOption],
	category: &ConfigurationOptionCategory,
) -> Option<(&'a ConfigurationOptionIdentifier, &'a SelectControl)> {
	return options.iter().find_map(|option| {
		return match &option.control {
			ConfigurationOptionControl::Select(control) if option.category == *category => {
				Some((&option.identifier, control))
			}
			_ => None,
		};
	});
}
