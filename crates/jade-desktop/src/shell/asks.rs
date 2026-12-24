//! The permission requests and the questions of the open session (D-0028, D-0080): what the person picked or wrote
//! for each, and whether this window sent the answer.
//!
//! The asks themselves come from `jade-client`, which keeps the ones that wait in the state of the session and the ones
//! that closed with who answered them. The window keeps only what the person does with them.

use std::collections::BTreeSet;

use jade_client::Ask;
use jade_client::AskKey;
use jade_protocol::ChoiceAnswer;
use jade_protocol::DismissedAnswer;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::Question;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::SessionIdentifier;
use jade_protocol::TextAnswer;
use rune::TextEdit;

use super::Intent;
use super::MainView;
use super::OpenSession;
use super::Refusal;
use super::ShellState;

/// The answer that the person gives an ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
	/// Picks one of the options of a permission request.
	Permission { request: PermissionRequestIdentifier, option: PermissionOptionIdentifier },

	/// Answers a question of the agent, or skips it with `dismissed`.
	Question { question: QuestionIdentifier, answer: QuestionAnswer },
}

impl Answer {
	/// The ask that it answers.
	#[must_use]
	pub fn key(&self) -> AskKey {
		return match self {
			Self::Permission { request, .. } => AskKey::Permission(request.clone()),
			Self::Question { question, .. } => AskKey::Question(question.clone()),
		};
	}
}

/// What the window keeps about one ask of the open session.
#[derive(Debug, Default)]
pub struct AskForm {
	/// The answer of a question answered with text, which starts as the text that the agent gives.
	pub text: TextEdit,

	/// The options that the person ticked, in a question that takes several.
	pub picked: BTreeSet<QuestionOptionIdentifier>,

	pub delivery: AnswerDelivery,
}

impl AskForm {
	/// The form of a question that just came.
	fn new(question: &Question) -> Self {
		let text = match &question.input {
			QuestionInput::Text(input) => TextEdit::new(input.initial_text.clone().unwrap_or_default()),
			QuestionInput::Choice(_) | QuestionInput::Confirmation(_) | QuestionInput::Unknown(_) => {
				TextEdit::default()
			}
		};

		return Self { text, ..Self::default() };
	}
}

/// Where the answer that this window gives an ask stands.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum AnswerDelivery {
	/// The person has not answered here.
	#[default]
	Editing,

	/// The answer is on its way to the host, and no other can leave.
	Sending,

	/// The host took the answer. The ask closes once the host says so.
	Sent,

	/// The host did not take the answer, as when another client answered first. The person can answer again while the
	/// ask waits.
	Refused(Refusal),
}

impl AnswerDelivery {
	/// Whether an answer can leave now: none is on its way, and the host took none.
	#[must_use]
	pub const fn can_send(&self) -> bool {
		return matches!(self, Self::Editing | Self::Refused(_));
	}

	/// Whether this window gave the answer that closes the ask, or one that is still on its way and may.
	#[must_use]
	pub const fn answered_here(&self) -> bool {
		return matches!(self, Self::Sending | Self::Sent);
	}
}

impl OpenSession {
	/// Whether the ask waits for an answer.
	#[must_use]
	pub fn is_pending(&self, key: &AskKey) -> bool {
		let Some(state) = &self.reading.state else {
			return false;
		};

		return match key {
			AskKey::Permission(identifier) => state
				.permission_requests
				.iter()
				.any(|request| return request.identifier == *identifier),
			AskKey::Question(identifier) => {
				state.questions.iter().any(|question| return question.identifier == *identifier)
			}
		};
	}
}

impl ShellState {
	/// Sends the answer of the person to an ask of the open session, and marks it on its way. This is the one way an
	/// answer leaves the window.
	///
	/// Nothing leaves for an ask that no longer waits, or while an answer to it is on its way or was taken.
	pub fn answer(&mut self, answer: Answer) {
		let key = answer.key();

		let Some(open) = self.open_session().filter(|open| return open.is_pending(&key)) else {
			return;
		};

		let session = open.identifier.clone();
		let form = self.asks.entry(key).or_default();

		if !form.delivery.can_send() {
			return;
		}

		form.delivery = AnswerDelivery::Sending;
		self.outbox.send(Intent::Answer { session, answer });
	}

	/// The asks of the open session that another client answered while the session showed, and that the person has
	/// not dismissed, in the order they closed (D-0028). An ask that this window answered, or was answering, needs no
	/// note, and a cancelled one closes without one, since the end of the turn says so.
	#[must_use]
	pub fn answered_elsewhere(&self) -> Vec<&Ask> {
		let Some(open) = self.open_session() else {
			return Vec::new();
		};

		return open
			.reading
			.closed
			.iter()
			.filter(|ask| {
				let key = ask.key();
				let here = self.asks.get(&key).is_some_and(|form| return form.delivery.answered_here());

				return ask.is_answered() && !here && !open.dismissed.contains(&key);
			})
			.collect();
	}

	/// Hides the note that another client answered the ask.
	pub fn dismiss_note(&mut self, key: AskKey) {
		if let MainView::Session(open) = &mut self.main {
			open.dismissed.insert(key);
		}
	}

	/// Answers the question with the text in its field.
	pub fn answer_with_text(&mut self, question: &QuestionIdentifier) {
		let key = AskKey::Question(question.clone());
		let text = self.asks.get(&key).map_or_default(|form| return form.text.text.clone());

		self.answer(Answer::Question { question: question.clone(), answer: QuestionAnswer::Text(TextAnswer { text }) });
	}

	/// Answers the question that takes several options with the ones the person ticked, in the order of the question.
	/// Nothing leaves while none is ticked.
	pub fn answer_with_picks(&mut self, question: &QuestionIdentifier) {
		let picked = self
			.asks
			.get(&AskKey::Question(question.clone()))
			.map(|form| return &form.picked);

		let asked = self
			.open_session()
			.and_then(|open| return open.reading.state.as_ref())
			.and_then(|state| return state.questions.iter().find(|asked| return asked.identifier == *question));

		let (Some(picked), Some(asked)) = (picked, asked) else {
			return;
		};

		let QuestionInput::Choice(choice) = &asked.input else {
			return;
		};

		let options: Vec<QuestionOptionIdentifier> = choice
			.options
			.iter()
			.filter(|option| return picked.contains(&option.identifier))
			.map(|option| return option.identifier.clone())
			.collect();

		if options.is_empty() {
			return;
		}

		self.answer(Answer::Question {
			question: question.clone(),
			answer: QuestionAnswer::Choice(ChoiceAnswer { options, text: None }),
		});
	}

	/// Skips the question: the agent learns that the person dismissed it.
	pub fn skip(&mut self, question: &QuestionIdentifier) {
		self.answer(Answer::Question {
			question: question.clone(),
			answer: QuestionAnswer::Dismissed(DismissedAnswer {}),
		});
	}

	/// Ticks an option of a question that takes several, or clears it.
	pub fn toggle_pick(&mut self, question: &QuestionIdentifier, option: &QuestionOptionIdentifier) {
		let picked = &mut self.asks.entry(AskKey::Question(question.clone())).or_default().picked;

		if !picked.remove(option) {
			picked.insert(option.clone());
		}
	}

	/// The field of a question answered with text.
	pub fn answer_text_mut(&mut self, question: &QuestionIdentifier) -> &mut TextEdit {
		return &mut self.asks.entry(AskKey::Question(question.clone())).or_default().text;
	}

	/// Gives each question of the open session that waits a form, once, so that the field of a question answered with
	/// text starts with the text that the agent gives.
	pub(super) fn track_questions(&mut self) {
		let MainView::Session(open) = &self.main else {
			return;
		};

		let questions = open.reading.state.iter().flat_map(|state| return &state.questions);

		for question in questions {
			self.asks
				.entry(AskKey::Question(question.identifier.clone()))
				.or_insert_with(|| return AskForm::new(question));
		}
	}

	/// The host took the answer to `ask` of `session`, or did not.
	pub(super) fn answered(&mut self, session: &SessionIdentifier, ask: AskKey, result: Result<(), Refusal>) {
		if self.open_session().is_none_or(|open| return open.identifier != *session) {
			return;
		}

		self.asks.entry(ask).or_default().delivery = match result {
			Ok(()) => AnswerDelivery::Sent,
			Err(refusal) => AnswerDelivery::Refused(refusal),
		};
	}
}
