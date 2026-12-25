use crate::Answerer;
use crate::QuestionIdentifier;
use crate::QuestionOptionIdentifier;
use crate::SessionIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// One option of a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOption {
	pub identifier: QuestionOptionIdentifier,

	/// The label of the option, for the person.
	pub label: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	/// How many characters are missing at the end of the label and of the
	/// description together, because they are longer than what an option carries.
	/// A text that misses some ends with an ellipsis. Left out when both are
	/// whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,
}

/// A question answered by picking among options, or in the person's own words
/// when the agent takes them (D-0147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceInput {
	pub options: Vec<QuestionOption>,

	/// Whether the person can pick more than one option.
	pub multiple: bool,

	/// Whether the agent takes a text of the person: in place of an option, or
	/// beside the picked ones when the person can pick more than one. Left out
	/// when it is false.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub takes_text: bool,
}

/// A question answered by yes or no.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmationInput {}

/// A question answered with text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextInput {
	/// Whether the answer can span several lines, as in an editor.
	pub multiline: bool,

	/// A hint shown in the empty field.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub placeholder: Option<String>,

	/// The text that the field starts with.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub initial_text: Option<String>,
}

open_union! {
	/// How the person answers a question.
	#[derive(Eq)]
	pub enum QuestionInput(tag = "type") {
		/// By picking among options.
		Choice(ChoiceInput) = "choice",

		/// By yes or no.
		Confirmation(ConfirmationInput) = "confirmation",

		/// With text.
		Text(TextInput) = "text",
	}
}

/// The options that the person picked, and what they wrote.
///
/// A question that
/// takes one option has either one option or a text, and a question that takes
/// more has at least one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceAnswer {
	pub options: Vec<QuestionOptionIdentifier>,

	/// The answer in the person's own words, when they wrote one. Only a
	/// question whose input has `takesText` takes it, and it holds more than
	/// white space.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
}

/// The person's yes or no.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationAnswer {
	pub confirmed: bool,
}

/// The text that the person wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextAnswer {
	pub text: String,
}

/// The person closed the question without answering it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DismissedAnswer {}

open_union! {
	/// The person's answer to a question. Its type matches the question's
	/// input, or is `dismissed`.
	#[derive(Eq)]
	pub enum QuestionAnswer(tag = "type") {
		/// The answer to a choice.
		Choice(ChoiceAnswer) = "choice",

		/// The answer to a confirmation.
		Confirmation(ConfirmationAnswer) = "confirmation",

		/// The answer to a text question.
		Text(TextAnswer) = "text",

		/// No answer: the person dismissed the question.
		Dismissed(DismissedAnswer) = "dismissed",
	}
}

open_enum! {
	/// Where a question is.
	pub enum QuestionStatus {
		/// The question waits for an answer.
		Pending = "pending",

		/// A person answered. The first answer wins.
		Answered = "answered",

		/// The turn was cancelled or ended before anyone answered.
		Cancelled = "cancelled",
	}
}

/// A question that an agent asks the person, such as a choice between options
/// (D-0080). A plugin never answers one itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Question {
	pub identifier: QuestionIdentifier,

	/// The question, for the person.
	pub title: String,

	/// More about the question, when the agent gives it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,

	/// How many characters are missing at the end of the title and of the detail
	/// together, because they are longer than what a question carries. A text that
	/// misses some ends with an ellipsis. Left out when both are whole.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,

	pub input: QuestionInput,
	pub status: QuestionStatus,

	/// The answer, once the question is answered.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answer: Option<QuestionAnswer>,

	/// The client that answered, once the question is answered (D-0097).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answered_by: Option<Answerer>,
}

/// The update of kind `session/question`: adds a question, or replaces the one
/// with the same identifier whole, as when it is answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionUpdate {
	pub session: SessionIdentifier,

	/// The question that the update adds or replaces.
	pub question: QuestionIdentifier,

	pub title: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,

	/// How many characters the title and the detail lack, as in `Question`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub characters_left_out: Option<u64>,

	pub input: QuestionInput,
	pub status: QuestionStatus,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answer: Option<QuestionAnswer>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answered_by: Option<Answerer>,
}
