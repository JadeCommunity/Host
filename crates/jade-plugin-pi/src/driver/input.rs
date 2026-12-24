use super::action::Action;
use super::command::Command;
use super::configuration::MODEL_OPTION;
use super::configuration::THINKING_LEVEL_OPTION;
use super::session::Session;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::PromptContent;
use jade_protocol::StopReason;
use serde_json::json;

impl Session {
	/// Translates what a person asks of the session.
	pub(super) fn on_command(&mut self, command: Command) -> Vec<Action> {
		return match command {
			Command::Prompt(content) => self.prompt(&content),
			Command::Cancel => self.cancel(),
			Command::AnswerPermission => Vec::new(),
			Command::AnswerQuestion { question, answer } => self.answer_question(&question, &answer),
			Command::ChangeConfiguration { option, value } => self.change_configuration(&option, &value),
		};
	}

	fn prompt(&mut self, content: &str) -> Vec<Action> {
		let text = serde_json::from_str::<Vec<PromptContent>>(content)
			.unwrap_or_default()
			.into_iter()
			.filter_map(|block| {
				return match block {
					PromptContent::Text(text) => Some(text.text),
					PromptContent::Unknown(_) => None,
				};
			})
			.collect::<Vec<_>>()
			.join("\n");

		self.running = true;
		self.reset_turn();

		if text.is_empty() {
			self.running = false;

			return vec![
				self.notice("The prompt has no text, and Pi takes only text."),
				Action::EndTurn(Some(StopReason::Refused)),
			];
		}

		return self.send_in_order("prompt", json!({ "message": text }));
	}

	/// Cancels the dialogs that wait, then asks Pi to abort. The turn ends
	/// when Pi settles with `aborted`, so the events that the run still
	/// prints reach a session that shows it as running. A prompt that Pi has
	/// not got yet starts no run, so its turn ends here.
	fn cancel(&mut self) -> Vec<Action> {
		let mut actions = self.cancel_dialogs();

		if self.drop_held_prompt() {
			self.running = false;
			actions.push(Action::EndTurn(Some(StopReason::Cancelled)));

			return actions;
		}

		actions.push(self.send("abort", serde_json::Value::Null));

		return actions;
	}

	fn change_configuration(&mut self, option: &str, value: &str) -> Vec<Action> {
		let Ok(ConfigurationOptionValue::Select(select)) = serde_json::from_str(value) else {
			return Vec::new();
		};

		return match option {
			MODEL_OPTION => {
				let Some(model) = self.configuration.find_model(&select.value) else {
					return Vec::new();
				};

				self.send_in_order("set_model", json!({ "provider": model.provider, "modelId": model.id }))
			}
			THINKING_LEVEL_OPTION => self.send_in_order("set_thinking_level", json!({ "level": select.value })),
			_ => Vec::new(),
		};
	}
}
