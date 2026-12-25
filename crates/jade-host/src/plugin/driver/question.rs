//! How much of what an agent asks reaches the person (T-0206).

use super::shortening::MAXIMUM_NAME_LENGTH;
use super::shortening::add_left_out;
use super::shortening::shorten_asked;
use super::shortening::shorten_words;
use jade_protocol::ChoiceInput;
use jade_protocol::Question;
use jade_protocol::QuestionInput;
use jade_protocol::TextInput;

/// The most options of a question. An extension of Pi can offer a list of its
/// own, such as the branches of a repository.
const MAXIMUM_OPTIONS: usize = 1000;

/// The most bytes of the text that a field starts with. The person edits a whole
/// document there, and sends it back as their answer.
const MAXIMUM_INITIAL_TEXT_LENGTH: usize = 1024 * 1024;

/// Keeps `question` within what a question carries. Each text that is too long
/// says how much of it is missing. An option keeps its identifier and its place.
///
/// An input of a type that this host does not know stays as it came.
///
/// # Errors
///
/// Refuses a question with more than [`MAXIMUM_OPTIONS`], because the person would
/// not know that they choose among fewer. Refuses one whose field starts with more
/// than [`MAXIMUM_INITIAL_TEXT_LENGTH`], because the person would answer with a
/// text that lost its end.
pub(super) fn bound(question: &mut Question) -> Result<(), String> {
	match &mut question.input {
		QuestionInput::Choice(choice) => bound_choice(choice)?,
		QuestionInput::Text(field) => bound_field(field)?,
		QuestionInput::Confirmation(_) | QuestionInput::Unknown(_) => {}
	}

	shorten_asked(&mut question.title, question.detail.as_mut(), &mut question.characters_left_out);

	return Ok(());
}

fn bound_choice(choice: &mut ChoiceInput) -> Result<(), String> {
	let options = choice.options.len();

	if options > MAXIMUM_OPTIONS {
		return Err(format!("the question has {options} options, and a question takes at most {MAXIMUM_OPTIONS}"));
	}

	for option in &mut choice.options {
		let from_label = shorten_words(&mut option.label, MAXIMUM_NAME_LENGTH);

		let from_description = option
			.description
			.as_mut()
			.map_or(0, |description| return shorten_words(description, MAXIMUM_NAME_LENGTH));

		add_left_out(&mut option.characters_left_out, from_label + from_description);
	}

	return Ok(());
}

fn bound_field(field: &mut TextInput) -> Result<(), String> {
	let length = field.initial_text.as_ref().map_or(0, String::len);

	if length > MAXIMUM_INITIAL_TEXT_LENGTH {
		return Err(format!(
			"the field of the question starts with {length} bytes, and it takes at most {MAXIMUM_INITIAL_TEXT_LENGTH}"
		));
	}

	// It is only a hint, and the ellipsis is enough.
	if let Some(placeholder) = &mut field.placeholder {
		shorten_words(placeholder, MAXIMUM_NAME_LENGTH);
	}

	return Ok(());
}

#[cfg(test)]
mod tests {
	use super::MAXIMUM_INITIAL_TEXT_LENGTH;
	use super::MAXIMUM_OPTIONS;
	use super::bound;
	use crate::plugin::driver::shortening::MAXIMUM_ASKED_LENGTH;
	use crate::plugin::driver::shortening::MAXIMUM_NAME_LENGTH;
	use jade_protocol::ChoiceInput;
	use jade_protocol::ConfirmationInput;
	use jade_protocol::Question;
	use jade_protocol::QuestionIdentifier;
	use jade_protocol::QuestionInput;
	use jade_protocol::QuestionOption;
	use jade_protocol::QuestionOptionIdentifier;
	use jade_protocol::QuestionStatus;
	use jade_protocol::TextInput;

	fn question(input: QuestionInput) -> Question {
		return Question {
			identifier: QuestionIdentifier::new("question"),
			title: "Go on?".to_owned(),
			detail: None,
			characters_left_out: None,
			input,
			status: QuestionStatus::Pending,
			answer: None,
			answered_by: None,
		};
	}

	fn choice(options: Vec<QuestionOption>) -> Question {
		return question(QuestionInput::Choice(ChoiceInput { options, multiple: false, takes_text: false }));
	}

	fn field(placeholder: &str, initial_text: &str) -> Question {
		return question(QuestionInput::Text(TextInput {
			multiline: true,
			placeholder: Some(placeholder.to_owned()),
			initial_text: Some(initial_text.to_owned()),
		}));
	}

	fn option(identifier: &str, label: &str, description: Option<&str>) -> QuestionOption {
		return QuestionOption {
			identifier: QuestionOptionIdentifier::new(identifier),
			label: label.to_owned(),
			description: description.map(str::to_owned),
			characters_left_out: None,
		};
	}

	/// `text` without its end, as the host keeps it in `room` bytes.
	fn cut_to(text: &str, room: usize) -> String {
		return format!("{}…", &text[..room - '…'.len_utf8()]);
	}

	#[test]
	fn a_question_that_fits_stays_whole() {
		let name = "a".repeat(MAXIMUM_NAME_LENGTH);
		let options = (0..MAXIMUM_OPTIONS)
			.map(|index| return option(&index.to_string(), &name, Some(&name)))
			.collect();

		for whole in [choice(options), field(&name, &"b".repeat(MAXIMUM_INITIAL_TEXT_LENGTH))] {
			let mut bounded = whole.clone();

			assert_eq!(bound(&mut bounded), Ok(()));
			assert_eq!(bounded, whole);
		}
	}

	#[test]
	fn a_long_text_says_how_much_is_missing_and_each_option_keeps_its_identifier() {
		let long = "a".repeat(MAXIMUM_ASKED_LENGTH + 10);
		let name = cut_to(&long, MAXIMUM_NAME_LENGTH);
		let missing = (long.len() - MAXIMUM_NAME_LENGTH + 3) as u64;

		let mut asked = Question {
			detail: Some(long.clone()),
			..choice(vec![
				option("yes", &long, Some(&long)),
				option("no", "No", Some(&long)),
				option("later", "Later", None),
			])
		};

		assert_eq!(bound(&mut asked), Ok(()));
		assert_eq!(asked.detail, Some(cut_to(&long, MAXIMUM_ASKED_LENGTH)));
		assert_eq!(asked.characters_left_out, Some(13));

		let QuestionInput::Choice(ChoiceInput { options, .. }) = asked.input else {
			panic!("the input stays a choice: {:?}", asked.input);
		};

		assert_eq!(
			options,
			[
				QuestionOption { characters_left_out: Some(2 * missing), ..option("yes", &name, Some(&name)) },
				QuestionOption { characters_left_out: Some(missing), ..option("no", "No", Some(&name)) },
				option("later", "Later", None),
			]
		);
	}

	#[test]
	fn a_question_with_too_many_options_is_refused_and_loses_none() {
		let options = (0..=MAXIMUM_OPTIONS)
			.map(|index| return option(&index.to_string(), "Main", None))
			.collect();

		assert_eq!(
			bound(&mut choice(options)),
			Err("the question has 1001 options, and a question takes at most 1000".to_owned())
		);
	}

	#[test]
	fn a_field_never_starts_with_a_text_that_lost_its_end() {
		let reason = "the field of the question starts with 1048577 bytes, and it takes at most 1048576";

		assert_eq!(bound(&mut field("", &"a".repeat(MAXIMUM_INITIAL_TEXT_LENGTH + 1))), Err(reason.to_owned()));
	}

	#[test]
	fn the_title_of_every_question_is_bounded() {
		let long = "a".repeat(MAXIMUM_ASKED_LENGTH + 1);

		for input in [question(QuestionInput::Confirmation(ConfirmationInput {})), field("", ""), choice(Vec::new())] {
			let mut asked = Question { title: long.clone(), ..input };

			assert_eq!(bound(&mut asked), Ok(()));
			assert_eq!((asked.title.len(), asked.characters_left_out), (MAXIMUM_ASKED_LENGTH, Some(4)));
		}
	}
}
