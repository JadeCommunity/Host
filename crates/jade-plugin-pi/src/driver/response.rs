use super::action::Action;
use super::record::AvailableCommands;
use super::record::AvailableModels;
use super::record::AvailableThinkingLevels;
use super::record::Model;
use super::record::PromptData;
use super::record::Response;
use super::record::State;
use super::session::Session;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SlashCommand;
use jade_protocol::SlashCommandsUpdate;
use jade_protocol::StopReason;
use jade_protocol::Update;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// What the person sees when Pi has no model provider. Pi's own text names
/// `/login` and its documentation, which the person cannot open from here.
const SIGN_IN_HINT: &str = "Pi has no model provider set up. Sign in on the host: run `pi` and use /login, or add a provider to models.json in Pi's configuration folder, then refresh the agents.";

/// How Pi starts its answer to a prompt when no model provider is set up.
const NO_PROVIDER_ERROR: &str = "No API key found";

impl Session {
	/// Translates the response to a command that the driver wrote. The answer
	/// to a change of model, accepted or not, lets the commands go that waited
	/// for it.
	pub(super) fn on_response(&mut self, response: Response) -> Vec<Action> {
		let answers_model = response.command == "set_model";
		let mut actions = self.translate_response(response);

		if answers_model {
			actions.extend(self.on_model_answered());
		}

		return actions;
	}

	fn translate_response(&mut self, response: Response) -> Vec<Action> {
		if !response.success {
			return self.on_failure(&response);
		}

		return match response.command.as_str() {
			"get_state" => self.on_state(response.data),
			"get_available_models" => {
				if let Some(AvailableModels { models }) = decode(response.data) {
					self.configuration.set_models(models);
				}

				self.configuration_actions()
			}
			"get_available_thinking_levels" => {
				if let Some(AvailableThinkingLevels { levels }) = decode(response.data) {
					self.configuration.set_levels(levels);
				}

				self.configuration_actions()
			}
			"get_commands" => on_commands(&self.identifier, decode(response.data)),
			"prompt" => self.on_prompt_accepted(decode(response.data)),
			"set_model" => self.on_model_set(decode(response.data)),
			_ => Vec::new(),
		};
	}

	fn on_state(&mut self, data: Option<Value>) -> Vec<Action> {
		let Some(state) = decode::<State>(data) else {
			return Vec::new();
		};

		self.configuration.set_state(state.model, state.thinking_level);

		let mut actions = vec![Action::emit(Update::SessionDetails(SessionDetailsUpdate {
			session: self.identifier.clone(),
			agent_session: state.session_id.map(AgentSessionIdentifier::new),
			title: state.session_name,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
		}))];

		actions.extend(self.configuration_actions());

		return actions;
	}

	/// An extension command that Pi handled starts no run, so there is no
	/// `agent_settled` to wait for.
	fn on_prompt_accepted(&mut self, data: Option<PromptData>) -> Vec<Action> {
		let handled = data.and_then(|data| return data.disposition).as_deref() == Some("handled");

		if handled && self.running {
			self.running = false;

			return vec![Action::EndTurn(Some(StopReason::TurnEnded))];
		}

		return Vec::new();
	}

	/// A model change brings its own thinking levels, which the driver asks for.
	fn on_model_set(&mut self, model: Option<Model>) -> Vec<Action> {
		let Some(model) = model else {
			return Vec::new();
		};

		self.configuration.set_model(model);

		return vec![self.send("get_available_thinking_levels", Value::Null)];
	}

	/// Shows the error text of Pi. A prompt that Pi did not accept starts no
	/// run, so its turn ends too. When Pi has no model provider, the driver
	/// tells the host that Pi needs a sign-in, and the host ends the turn and
	/// the process, because Pi can do nothing before then.
	fn on_failure(&mut self, response: &Response) -> Vec<Action> {
		let error = response
			.error
			.clone()
			.unwrap_or_else(|| return format!("Pi could not run {}.", response.command));

		let prompt = response.command == "prompt";
		let needs_sign_in = prompt && error.contains(NO_PROVIDER_ERROR);

		let mut actions = vec![self.notice(&error)];

		if prompt && self.running {
			self.running = false;

			if !needs_sign_in {
				actions.push(Action::EndTurn(Some(StopReason::Refused)));
			}
		}

		if needs_sign_in {
			actions.push(Action::SignInRequired(SIGN_IN_HINT.to_owned()));
		}

		return actions;
	}
}

fn on_commands(session: &jade_protocol::SessionIdentifier, commands: Option<AvailableCommands>) -> Vec<Action> {
	let Some(AvailableCommands { commands }) = commands else {
		return Vec::new();
	};

	let slash_commands = commands
		.into_iter()
		.map(|command| {
			return SlashCommand {
				name: command.name,
				description: command.description.unwrap_or_default(),
				input_hint: None,
			};
		})
		.collect();

	return vec![Action::emit(Update::SessionSlashCommands(SlashCommandsUpdate {
		session: session.clone(),
		slash_commands,
	}))];
}

/// The data of a response, when it has the shape that the driver expects.
fn decode<T>(data: Option<Value>) -> Option<T>
where
	T: DeserializeOwned,
{
	return data.and_then(|data| return serde_json::from_value(data).ok());
}
