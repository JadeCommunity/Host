use jade_protocol::Answerer;
use jade_protocol::ChoiceAnswer;
use jade_protocol::ChoiceInput;
use jade_protocol::PermissionAnswerError;
use jade_protocol::PermissionAnswerParameters;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::Question;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionAnswerError;
use jade_protocol::QuestionAnswerParameters;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionStatus;
use jade_protocol::QuestionUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::Update;
use jade_protocol::method::reason::AnswerInvalid;
use jade_protocol::method::reason::PermissionOptionNotFound;
use jade_protocol::method::reason::PermissionRequestNotFound;
use jade_protocol::method::reason::PermissionRequestNotPending;
use jade_protocol::method::reason::QuestionNotFound;
use jade_protocol::method::reason::QuestionNotPending;
use std::collections::HashMap;

/// What identifies an ask of a session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AskKey {
	Permission(PermissionRequestIdentifier),
	Question(QuestionIdentifier),
}

/// A permission request or a question that the agent asked the person
/// (D-0080), with its status. Both travel the same way: every client sees
/// it, and the first answer wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
	Permission(PermissionRequest),
	Question(Question),
}

impl Ask {
	pub fn key(&self) -> AskKey {
		return match self {
			Self::Permission(request) => AskKey::Permission(request.identifier.clone()),
			Self::Question(question) => AskKey::Question(question.identifier.clone()),
		};
	}

	/// What the agent asks, in a few words.
	pub fn title(&self) -> &str {
		return match self {
			Self::Permission(request) => &request.title,
			Self::Question(question) => &question.title,
		};
	}

	/// What the agent says besides the title.
	pub fn detail(&self) -> Option<&str> {
		return match self {
			Self::Permission(request) => request.detail.as_deref(),
			Self::Question(question) => question.detail.as_deref(),
		};
	}

	/// Whether the ask waits for an answer.
	pub fn is_pending(&self) -> bool {
		return match self {
			Self::Permission(request) => request.status == PermissionRequestStatus::Pending,
			Self::Question(question) => question.status == QuestionStatus::Pending,
		};
	}

	/// The update of `session` that publishes the ask as it is.
	pub fn update(&self, session: &SessionIdentifier) -> Update {
		return match self {
			Self::Permission(request) => Update::SessionPermissionRequest(PermissionRequestUpdate {
				session: session.clone(),
				request: request.identifier.clone(),
				tool_call: request.tool_call.clone(),
				title: request.title.clone(),
				detail: request.detail.clone(),
				characters_left_out: request.characters_left_out,
				content: request.content.clone(),
				options: request.options.clone(),
				status: request.status.clone(),
				selected_option: request.selected_option.clone(),
				answered_by: request.answered_by.clone(),
			}),
			Self::Question(question) => Update::SessionQuestion(QuestionUpdate {
				session: session.clone(),
				question: question.identifier.clone(),
				title: question.title.clone(),
				detail: question.detail.clone(),
				characters_left_out: question.characters_left_out,
				input: question.input.clone(),
				status: question.status.clone(),
				answer: question.answer.clone(),
				answered_by: question.answered_by.clone(),
			}),
		};
	}

	/// The ask that `update` carries, when it is an update of an ask.
	fn of(update: &Update) -> Option<Self> {
		return match update {
			Update::SessionPermissionRequest(update) => Some(Self::Permission(PermissionRequest {
				identifier: update.request.clone(),
				tool_call: update.tool_call.clone(),
				title: update.title.clone(),
				detail: update.detail.clone(),
				characters_left_out: update.characters_left_out,
				content: update.content.clone(),
				options: update.options.clone(),
				status: update.status.clone(),
				selected_option: update.selected_option.clone(),
				answered_by: update.answered_by.clone(),
			})),
			Update::SessionQuestion(update) => Some(Self::Question(Question {
				identifier: update.question.clone(),
				title: update.title.clone(),
				detail: update.detail.clone(),
				characters_left_out: update.characters_left_out,
				input: update.input.clone(),
				status: update.status.clone(),
				answer: update.answer.clone(),
				answered_by: update.answered_by.clone(),
			})),
			_ => None,
		};
	}

	fn cancel(&mut self) {
		match self {
			Self::Permission(request) => {
				request.status = PermissionRequestStatus::Cancelled;
				request.content = Vec::new();
			}
			Self::Question(question) => question.status = QuestionStatus::Cancelled,
		}
	}
}

/// Every ask of a session, pending or resolved, in the order the agent asked.
/// The updates of the session's topic build it, as they build the transcript,
/// and an ask keeps its position.
#[derive(Debug, Clone, Default)]
pub struct Requests {
	asks: Vec<Ask>,
	positions: HashMap<AskKey, usize>,
}

impl Requests {
	/// The asks that the store kept, in their order.
	pub(super) fn new(asks: Vec<Ask>) -> Self {
		let positions = asks
			.iter()
			.enumerate()
			.map(|(position, ask)| return (ask.key(), position))
			.collect();

		return Self { asks, positions };
	}

	/// Adds the ask that `update` carries, or replaces the one with its key,
	/// and returns its position. Returns nothing for an update of another
	/// kind.
	pub(super) fn apply(&mut self, update: &Update) -> Option<usize> {
		let ask = Ask::of(update)?;
		let key = ask.key();

		if let Some(&position) = self.positions.get(&key) {
			self.asks[position] = ask;

			return Some(position);
		}

		let position = self.asks.len();

		self.positions.insert(key, position);
		self.asks.push(ask);

		return Some(position);
	}

	/// The ask at `position`.
	pub(super) fn ask(&self, position: usize) -> Option<&Ask> {
		return self.asks.get(position);
	}

	/// The asks that wait for an answer, in the order the agent asked them.
	pub fn pending(&self) -> impl Iterator<Item = &Ask> {
		return self.asks.iter().filter(|ask| return ask.is_pending());
	}

	/// The permission requests and the questions that wait for an answer, as a client
	/// gets them.
	pub fn pending_for_client(&self) -> (Vec<PermissionRequest>, Vec<Question>) {
		let mut permission_requests = Vec::new();
		let mut questions = Vec::new();

		for ask in self.pending() {
			match ask {
				Ask::Permission(request) => permission_requests.push(request.clone()),
				Ask::Question(question) => questions.push(question.clone()),
			}
		}

		return (permission_requests, questions);
	}

	/// The update that answers the permission request of `parameters` with
	/// its option, as the client `by` did. Only a request that waits takes an
	/// answer, so the first answer wins. The answer takes the content away,
	/// because nobody can tell from it whether a change happened.
	///
	/// # Errors
	///
	/// Fails when the session has no such request, when it no longer waits, and
	/// when it has no such option.
	pub fn answer_permission(
		&self,
		parameters: &PermissionAnswerParameters,
		by: Answerer,
	) -> Result<Update, PermissionAnswerError> {
		let PermissionAnswerParameters { session, request, option } = parameters;

		let Some(Ask::Permission(found)) = self.find(&AskKey::Permission(request.clone())) else {
			return Err(PermissionRequestNotFound { session: session.clone(), request: request.clone() }.into());
		};

		if found.status != PermissionRequestStatus::Pending {
			let status = found.status.clone();

			return Err(
				PermissionRequestNotPending { session: session.clone(), request: request.clone(), status }.into()
			);
		}

		if !found.options.iter().any(|known| return known.identifier == *option) {
			let option = option.clone();

			return Err(PermissionOptionNotFound { session: session.clone(), request: request.clone(), option }.into());
		}

		let answered = PermissionRequest {
			status: PermissionRequestStatus::Answered,
			selected_option: Some(option.clone()),
			answered_by: Some(by),
			content: Vec::new(),
			..found.clone()
		};

		return Ok(Ask::Permission(answered).update(session));
	}

	/// The update that answers the question of `parameters`, as the client
	/// `by` did. Only a question that waits takes an answer, so the first
	/// answer wins.
	///
	/// # Errors
	///
	/// Fails when the session has no such question, when it no longer waits,
	/// and when the answer does not fit it.
	pub fn answer_question(
		&self,
		parameters: &QuestionAnswerParameters,
		by: Answerer,
	) -> Result<Update, QuestionAnswerError> {
		let QuestionAnswerParameters { session, question, answer } = parameters;

		let Some(Ask::Question(found)) = self.find(&AskKey::Question(question.clone())) else {
			return Err(QuestionNotFound { session: session.clone(), question: question.clone() }.into());
		};

		if found.status != QuestionStatus::Pending {
			let status = found.status.clone();

			return Err(QuestionNotPending { session: session.clone(), question: question.clone(), status }.into());
		}

		if !fits(&found.input, answer) {
			return Err(AnswerInvalid { session: session.clone(), question: question.clone() }.into());
		}

		let answered = Question {
			status: QuestionStatus::Answered,
			answer: Some(answer.clone()),
			answered_by: Some(by),
			..found.clone()
		};

		return Ok(Ask::Question(answered).update(session));
	}

	/// An update of `session` that cancels each ask that waits.
	pub fn cancellations(&self, session: &SessionIdentifier) -> Vec<Update> {
		return self
			.pending()
			.map(|ask| {
				let mut cancelled = ask.clone();
				cancelled.cancel();

				return cancelled.update(session);
			})
			.collect();
	}

	/// Cancels each ask that waits, without an update, as when the host
	/// stopped while the agent asked. Returns their positions.
	pub(super) fn cancel_pending(&mut self) -> Vec<usize> {
		let mut cancelled = Vec::new();

		for (position, ask) in self.asks.iter_mut().enumerate() {
			if !ask.is_pending() {
				continue;
			}

			ask.cancel();
			cancelled.push(position);
		}

		return cancelled;
	}

	fn find(&self, key: &AskKey) -> Option<&Ask> {
		return self.positions.get(key).and_then(|&position| return self.asks.get(position));
	}
}

/// Whether `answer` fits a question with `input`: its type is the type of the
/// input, and a choice fits as [`choice_fits`] says. Dismissing a question
/// always fits.
fn fits(input: &QuestionInput, answer: &QuestionAnswer) -> bool {
	return match (input, answer) {
		(_, QuestionAnswer::Dismissed(_))
		| (QuestionInput::Confirmation(_), QuestionAnswer::Confirmation(_))
		| (QuestionInput::Text(_), QuestionAnswer::Text(_)) => true,
		(QuestionInput::Choice(choice), QuestionAnswer::Choice(answer)) => choice_fits(choice, answer),
		(QuestionInput::Unknown(input), QuestionAnswer::Unknown(answer)) => input.tag == answer.tag,
		_ => false,
	};
}

/// Whether `answer` names only options of the question, has a text only when
/// the question takes one (D-0147), and answers something: exactly one option
/// or a text when the question takes one option, and at least one of either
/// when it takes more. A blank text never fits, because the agent would get an
/// answer that says nothing.
fn choice_fits(choice: &ChoiceInput, answer: &ChoiceAnswer) -> bool {
	let known = answer
		.options
		.iter()
		.all(|picked| return choice.options.iter().any(|option| return option.identifier == *picked));

	let text_fits = answer
		.text
		.as_ref()
		.is_none_or(|text| return choice.takes_text && !text.trim().is_empty());

	let given = answer.options.len() + usize::from(answer.text.is_some());

	return known && text_fits && (given == 1 || (choice.multiple && given > 1));
}
