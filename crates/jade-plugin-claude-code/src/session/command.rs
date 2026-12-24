//! The commands of the person.

use super::Session;
use crate::action::Action;
use crate::configuration::EFFORT_OPTION;
use crate::configuration::MODEL_OPTION;
use crate::configuration::PERMISSION_MODE_OPTION;
use crate::request;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswer;
use jade_protocol::StopReason;
use jade_protocol::ToolCallStatus;
use serde_json::Value;

/// The identifier of the option of a permission request that lets the tool run.
pub const ALLOW_OPTION: &str = "allow";

/// The identifier of the option of a permission request that refuses the tool.
pub const REJECT_OPTION: &str = "reject";

impl Session {
	/// A prompt starts a turn.
	pub(super) fn prompt(&mut self, prompt: &[PromptContent]) -> Vec<Action> {
		self.turn_running = true;

		return vec![Action::Write(request::user_message(prompt))];
	}

	/// Interrupts the turn. The turn ends here and not at the `result` frame
	/// that follows, so that the person can send another prompt at once. The
	/// driver drops the frames of the cancelled turn up to that `result`.
	pub(super) fn cancel(&mut self) -> Vec<Action> {
		if !self.turn_running {
			return Vec::new();
		}

		let closed = self.close_turn();
		self.discarding = true;

		let mut actions = Vec::with_capacity(closed.len() + 2);
		actions.push(Action::Write(request::interrupt(&self.next_request())));
		actions.extend(closed);
		actions.push(Action::EndTurn(Some(StopReason::Cancelled)));

		return actions;
	}

	/// The person answered a permission request.
	pub(super) fn answer_permission(&mut self, request: &str, option: &str) -> Vec<Action> {
		let allowed = match option {
			ALLOW_OPTION => true,
			REJECT_OPTION => false,
			_ => return Vec::new(),
		};

		let Some(pending) = self.permissions.remove(request) else {
			return Vec::new();
		};

		let mut actions = Vec::new();

		if allowed {
			actions.push(Action::Write(request::allow(request, &pending.input)));
		}

		if !allowed {
			actions.push(Action::Write(request::deny(request, request::REFUSED_MESSAGE)));
		}

		// A tool call that the plugin never showed, as the call of a subagent, gets no status, because a
		// status alone would add an entry without a title.
		let Some(tool_use_identifier) = pending
			.tool_use_identifier
			.filter(|identifier| return self.tools.contains_key(identifier))
		else {
			return actions;
		};

		if allowed {
			actions.push(self.tool_call_status(&tool_use_identifier, ToolCallStatus::Running));

			return actions;
		}

		self.refused.insert(tool_use_identifier.clone());
		actions.push(self.tool_call_status(&tool_use_identifier, ToolCallStatus::Cancelled));

		return actions;
	}

	/// The person answered one question of an `AskUserQuestion` call. Claude
	/// Code gets the answers once every question has one.
	pub(super) fn answer_question(&mut self, question: &str, answer: &QuestionAnswer) -> Vec<Action> {
		let Some((request, index)) = question.rsplit_once(':') else {
			return Vec::new();
		};

		let Ok(index) = index.parse::<usize>() else {
			return Vec::new();
		};

		let Some(pending) = self.questions.get_mut(request) else {
			return Vec::new();
		};

		if index >= pending.texts.len() {
			return Vec::new();
		}

		if matches!(answer, QuestionAnswer::Dismissed(_)) {
			self.questions.remove(request);

			return vec![Action::Write(request::deny(request, request::DISMISSED_MESSAGE))];
		}

		let Some(text) = answer_text(answer, pending.options.get(index)) else {
			return Vec::new();
		};

		pending.answers.insert(index, text);

		if pending.answers.len() < pending.texts.len() {
			return Vec::new();
		}

		let Some(pending) = self.questions.remove(request) else {
			return Vec::new();
		};

		let answers: serde_json::Map<String, Value> = pending
			.answers
			.iter()
			.map(|(position, answer)| return (pending.texts[*position].clone(), Value::String(answer.clone())))
			.collect();

		let mut input = pending.input;

		if let Some(object) = input.as_object_mut() {
			object.insert("answers".to_owned(), Value::Object(answers));
		}

		return vec![Action::Write(request::allow(request, &input))];
	}

	/// Asks Claude Code to change the model, the effort or the permission mode.
	/// The option changes when Claude Code accepts the value.
	pub(super) fn change_configuration(&mut self, option: &str, value: &ConfigurationOptionValue) -> Vec<Action> {
		let ConfigurationOptionValue::Select(select) = value else {
			return Vec::new();
		};

		let build = match option {
			MODEL_OPTION => request::set_model,
			EFFORT_OPTION => request::set_effort,
			PERMISSION_MODE_OPTION => request::set_permission_mode,
			_ => return Vec::new(),
		};

		let request = self.next_request();
		let frame = build(&request, &select.value);

		self.pending_changes.insert(request, (option.to_owned(), select.value.clone()));

		return vec![Action::Write(frame)];
	}
}

const fn yes_or_no(confirmed: bool) -> &'static str {
	if confirmed {
		return "Yes";
	}

	return "No";
}

/// The answer as Claude Code takes it: the labels of the options that the
/// person picked and the text that they wrote, separated by commas.
fn answer_text(answer: &QuestionAnswer, options: Option<&Vec<String>>) -> Option<String> {
	return match answer {
		QuestionAnswer::Choice(choice) => {
			let options = options?;

			let labels = choice.options.iter().map(|picked| {
				let index: usize = picked.as_str().parse().ok()?;

				return options.get(index).map(String::as_str);
			});

			let parts: Option<Vec<&str>> = labels.chain(choice.text.as_deref().map(Some)).collect();

			parts.map(|parts| return parts.join(", "))
		}
		QuestionAnswer::Text(text) => Some(text.text.clone()),
		QuestionAnswer::Confirmation(confirmation) => Some(yes_or_no(confirmation.confirmed).to_owned()),
		QuestionAnswer::Dismissed(_) | QuestionAnswer::Unknown(_) => None,
	};
}
