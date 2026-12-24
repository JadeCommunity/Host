//! What Claude Code asks the client, and how it answers the requests of the
//! driver.

use super::PendingPermission;
use super::PendingQuestions;
use super::SETTINGS_REQUEST;
use super::Session;
use crate::action::Action;
use crate::frame::ControlRequest;
use crate::frame::ControlRequestFrame;
use crate::frame::ControlResponseFrame;
use crate::session::command::ALLOW_OPTION;
use crate::session::command::REJECT_OPTION;
use crate::tool::QUESTION_TOOL;
use crate::tool::permission_title;
use jade_protocol::ChoiceInput;
use jade_protocol::ConfigurationOptionsUpdate;
use jade_protocol::PermissionOption;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::Question;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOption;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::ToolCallIdentifier;
use jade_protocol::ToolCallStatus;
use jade_protocol::Update;
use serde_json::Value;
use std::collections::BTreeMap;

impl Session {
	/// Claude Code asks whether it may use a tool. A call of `AskUserQuestion`
	/// is a question for the person, and every other tool a permission request.
	pub(super) fn on_control_request(&mut self, frame: ControlRequestFrame) -> Vec<Action> {
		let ControlRequest::CanUseTool { tool_name, input, tool_use_id } = frame.request else {
			return Vec::new();
		};

		if tool_name == QUESTION_TOOL
			&& let Some(actions) = self.ask_questions(&frame.request_id, &input)
		{
			return actions;
		}

		return self.ask_permission(frame.request_id, &tool_name, input, tool_use_id);
	}

	/// Claude Code answers a request of the driver.
	pub(super) fn on_control_response(&mut self, frame: ControlResponseFrame) -> Vec<Action> {
		let response = frame.response;
		let accepted = response.subtype == "success";

		if response.request_id == self.initialize_request {
			if accepted {
				self.configuration.initialize(&response.response);
			}

			return self.configuration_options();
		}

		if response.request_id == SETTINGS_REQUEST {
			if accepted && self.configuration.read_settings(&response.response) {
				return self.configuration_options();
			}

			return Vec::new();
		}

		let Some((option, value)) = self.pending_changes.remove(&response.request_id) else {
			return Vec::new();
		};

		if accepted {
			self.configuration.accept(&option, &value);
		}

		// A refused change sends the options again, so that a client shows the value that holds.
		return self.configuration_options();
	}

	/// The update with the configuration options, once Claude Code reported them.
	pub(super) fn configuration_options(&self) -> Vec<Action> {
		let Some(configuration_options) = self.configuration.options() else {
			return Vec::new();
		};

		return vec![Action::Emit(Update::SessionConfigurationOptions(ConfigurationOptionsUpdate {
			session: self.identifier.clone(),
			configuration_options,
		}))];
	}

	fn ask_permission(
		&mut self,
		request: String,
		tool_name: &str,
		input: Value,
		tool_use_identifier: Option<String>,
	) -> Vec<Action> {
		let mut actions = Vec::new();

		// The tool call waits for the answer, and the person sees it as pending until then.
		let waiting = tool_use_identifier
			.as_deref()
			.filter(|identifier| return self.tools.contains_key(*identifier));

		if let Some(identifier) = waiting {
			actions.push(self.tool_call_status(identifier, ToolCallStatus::Pending));
		}

		actions.push(Action::AskPermission(PermissionRequest {
			identifier: PermissionRequestIdentifier::new(&request),
			tool_call: tool_use_identifier.as_deref().map(ToolCallIdentifier::new),
			title: permission_title(tool_name, &input),
			options: vec![
				PermissionOption {
					identifier: PermissionOptionIdentifier::new(ALLOW_OPTION),
					name: "Allow".to_owned(),
					kind: PermissionOptionKind::AllowOnce,
				},
				PermissionOption {
					identifier: PermissionOptionIdentifier::new(REJECT_OPTION),
					name: "Reject".to_owned(),
					kind: PermissionOptionKind::RejectOnce,
				},
			],
			status: PermissionRequestStatus::Pending,
			selected_option: None,
			answered_by: None,
		}));

		self.permissions
			.insert(request, PendingPermission { input, tool_use_identifier });

		return actions;
	}

	/// Turns the questions of an `AskUserQuestion` call into questions of the
	/// session model, one for each. Nothing stands for an input that has none.
	fn ask_questions(&mut self, request: &str, input: &Value) -> Option<Vec<Action>> {
		let asked = input.get("questions")?.as_array()?;

		if asked.is_empty() {
			return None;
		}

		let mut texts = Vec::with_capacity(asked.len());
		let mut options = Vec::with_capacity(asked.len());
		let mut actions = Vec::with_capacity(asked.len());

		for (index, question) in asked.iter().enumerate() {
			let text = question.get("question")?.as_str()?.to_owned();
			let labels = question_options(question);

			actions.push(Action::AskQuestion(Question {
				identifier: QuestionIdentifier::new(format!("{request}:{index}")),
				title: text.clone(),
				detail: non_empty_text(question, "header"),
				input: QuestionInput::Choice(ChoiceInput {
					options: labels.iter().enumerate().map(question_option).collect(),
					multiple: question.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
					// Claude Code tells the model that the client adds an option for another answer.
					takes_text: true,
				}),
				status: QuestionStatus::Pending,
				answer: None,
				answered_by: None,
			}));

			texts.push(text);
			options.push(labels.into_iter().map(|option| return option.label).collect());
		}

		let pending = PendingQuestions { input: input.clone(), texts, options, answers: BTreeMap::new() };
		self.questions.insert(request.to_owned(), pending);

		return Some(actions);
	}
}

struct AskedOption {
	label: String,
	description: Option<String>,
}

fn question_option((position, option): (usize, &AskedOption)) -> QuestionOption {
	return QuestionOption {
		identifier: QuestionOptionIdentifier::new(position.to_string()),
		label: option.label.clone(),
		description: option.description.clone(),
	};
}

fn question_options(question: &Value) -> Vec<AskedOption> {
	let Some(options) = question.get("options").and_then(Value::as_array) else {
		return Vec::new();
	};

	return options
		.iter()
		.filter_map(|option| {
			let label = option.get("label")?.as_str()?.to_owned();

			return Some(AskedOption { label, description: non_empty_text(option, "description") });
		})
		.collect();
}

fn non_empty_text(value: &Value, key: &str) -> Option<String> {
	return value
		.get(key)
		.and_then(Value::as_str)
		.filter(|text| return !text.is_empty())
		.map(str::to_owned);
}
