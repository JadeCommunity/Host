use super::action::Action;
use super::record::DialogRequest;
use super::session::Session;
use super::session::write_line;
use jade_protocol::ChoiceInput;
use jade_protocol::ConfirmationInput;
use jade_protocol::Question;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOption;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::TextInput;
use serde_json::Value;
use serde_json::json;

/// A dialog that an extension opened and the person has not answered.
#[derive(Debug)]
pub enum Dialog {
	/// A `select`. Each option is the text Pi gave, and the identifier of the
	/// option in the question is its position.
	Choice(Vec<String>),

	/// A `confirm`.
	Confirmation,

	/// An `input` or an `editor`.
	Text,
}

impl Session {
	/// Turns the dialogs of an extension into questions. The other requests
	/// of the extension interface, such as notifications and widgets, need no
	/// answer and nothing in the session model shows them.
	pub(super) fn on_dialog_request(&mut self, request: DialogRequest) -> Vec<Action> {
		let (dialog, input, detail) = match request.method.as_str() {
			"select" => {
				let options = request
					.options
					.iter()
					.enumerate()
					.map(|(index, label)| {
						return QuestionOption {
							identifier: QuestionOptionIdentifier::new(index.to_string()),
							label: label.clone(),
							description: None,
						};
					})
					.collect();

				// Pi gives the extension any text that comes back, but an extension expects one of its options.
				let input = ChoiceInput { options, multiple: false, takes_text: false };

				(Dialog::Choice(request.options), QuestionInput::Choice(input), None)
			}
			"confirm" => (Dialog::Confirmation, QuestionInput::Confirmation(ConfirmationInput {}), request.message),
			"input" => (
				Dialog::Text,
				QuestionInput::Text(TextInput {
					multiline: false,
					placeholder: request.placeholder,
					initial_text: None,
				}),
				None,
			),
			"editor" => (
				Dialog::Text,
				QuestionInput::Text(TextInput { multiline: true, placeholder: None, initial_text: request.prefill }),
				None,
			),
			_ => return Vec::new(),
		};

		let question = Question {
			identifier: QuestionIdentifier::new(request.id.as_str()),
			title: request.title.unwrap_or_default(),
			detail,
			input,
			status: QuestionStatus::Pending,
			answer: None,
			answered_by: None,
		};

		self.dialogs.insert(request.id, dialog);

		return vec![Action::AskQuestion(Box::new(question))];
	}

	/// Sends the person's answer to the dialog it belongs to. An answer that
	/// does not fit the dialog, or a dismissal, cancels the dialog.
	pub(super) fn answer_question(&mut self, question: &str, answer: &str) -> Vec<Action> {
		let Some(dialog) = self.dialogs.remove(question) else {
			return Vec::new();
		};

		let answer = serde_json::from_str::<QuestionAnswer>(answer).ok();

		let fields = match (&dialog, answer) {
			(Dialog::Choice(options), Some(QuestionAnswer::Choice(choice))) => choice
				.options
				.first()
				.and_then(|option| return option.as_str().parse::<usize>().ok())
				.and_then(|index| return options.get(index))
				.map(|value| return json!({ "value": value })),
			(Dialog::Confirmation, Some(QuestionAnswer::Confirmation(confirmation))) => {
				Some(json!({ "confirmed": confirmation.confirmed }))
			}
			(Dialog::Text, Some(QuestionAnswer::Text(text))) => Some(json!({ "value": text.text })),
			_ => None,
		};

		return vec![dialog_response(question, fields)];
	}

	/// Cancels every dialog that waits, so that an extension does not hold the
	/// run that the person cancels.
	pub(super) fn cancel_dialogs(&mut self) -> Vec<Action> {
		return std::mem::take(&mut self.dialogs)
			.into_keys()
			.map(|identifier| return dialog_response(&identifier, None))
			.collect();
	}
}

/// The `extension_ui_response` for a dialog. Without `fields` it cancels it.
fn dialog_response(identifier: &str, fields: Option<Value>) -> Action {
	let mut response = json!({ "type": "extension_ui_response", "id": identifier });

	let fields = fields.unwrap_or_else(|| return json!({ "cancelled": true }));

	if let (Some(response), Value::Object(fields)) = (response.as_object_mut(), fields) {
		response.extend(fields);
	}

	return write_line(&response);
}
