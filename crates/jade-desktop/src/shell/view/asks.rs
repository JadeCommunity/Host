use jade_client::Ask;
use jade_client::AskKey;
use jade_protocol::ChoiceAnswer;
use jade_protocol::ChoiceInput;
use jade_protocol::ConfirmationAnswer;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequest;
use jade_protocol::Question;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOption;
use jade_protocol::SessionSnapshot;
use jade_protocol::TextInput;
use rune::Color;
use rune::El;
use rune::TextEdit;
use rune::Tx;
use rune::col;
use rune::el;
use rune::icon;
use rune::row;
use rune::text;

use crate::components::Button;
use crate::components::Checkbox;
use crate::components::IconButton;
use crate::components::PromptField;
use crate::icons::generated::REICON_ALERT_CIRCLE_FILLED;
use crate::icons::generated::REICON_CHECK_CIRCLE;
use crate::icons::generated::REICON_X;
use crate::shell::Answer;
use crate::shell::AnswerDelivery;
use crate::shell::AskForm;
use crate::shell::ShellState;
use crate::theme::Theme;

/// What the empty field of a question answered with text says, when the agent gives no hint.
const TEXT_PLACEHOLDER: &str = "Your answer";

/// The threat model in the Documentation repository. It says that in M-0001 any program that runs as the host's user
/// can answer a permission request, not only the person at this window (D-0048, T-0028).
const THREAT_MODEL_URL: &str = "https://github.com/JadeCommunity/Documentation/blob/main/threat-model.md";

/// What the agent of the open session asks the person, between the plan and the composer, where the person acts: a
/// card for each permission request that waits, then one for each question, in the order the agent asked (D-0028,
/// D-0080), then a note for each ask that another client answered. Nothing when nothing waits or needs a note.
pub fn asks(state: &ShellState, snapshot: &SessionSnapshot, theme: &Theme) -> Option<El> {
	let notes = state.answered_elsewhere();

	if snapshot.permission_requests.is_empty() && snapshot.questions.is_empty() && notes.is_empty() {
		return None;
	}

	let requests = snapshot
		.permission_requests
		.iter()
		.map(|request| return permission_card(state, request, theme));

	let questions = snapshot
		.questions
		.iter()
		.map(|question| return question_card(state, question, theme));

	return Some(
		col()
			.key("asks")
			.w_full()
			.gap(theme.spacing.small)
			.children(requests)
			.children(questions)
			.children(notes.into_iter().map(|ask| return note(ask, theme))),
	);
}

/// A note that another client answered an ask: what the agent asked, who answered and how, and a button that hides
/// the note.
fn note(ask: &Ask, theme: &Theme) -> El {
	let colors = &theme.colors;
	let prefix = key_prefix(&ask.key());
	let title = match ask {
		Ask::Permission(request) => request.title.as_str(),
		Ask::Question(question) => question.title.as_str(),
	};

	let dismissed = ask.key();
	let dismiss = IconButton::new(&REICON_X, "Dismiss")
		.on_press(move |state: &mut ShellState, _: &mut Tx| state.dismiss_note(dismissed.clone()))
		.build(theme)
		.key([prefix.as_str(), "/dismiss"].concat());

	let words = col()
		.grow(1.0)
		.shrink()
		.child(text(title).truncate().font(theme.typography.body).color(colors.text_secondary))
		.child(
			text(answer_words(ask))
				.key([prefix.as_str(), "/answered-by"].concat())
				.truncate()
				.font(theme.typography.caption)
				.color(colors.text_tertiary),
		);

	return row()
		.key([prefix.as_str(), "/answered"].concat())
		.role("status")
		.w_full()
		.pl(theme.spacing.medium)
		.pr(theme.spacing.small)
		.py(theme.spacing.small)
		.gap(theme.spacing.small)
		.items_center()
		.radius(theme.radii.large)
		.border(theme.sizes.divider, colors.border_subtle)
		.child(
			icon(&REICON_CHECK_CIRCLE, theme.sizes.row_icon)
				.color(colors.text_tertiary)
				.a11y_hidden(),
		)
		.child(words)
		.child(dismiss);
}

/// Who answered an ask, and with what: the option of a request, the options, yes or no, or the text of a question.
fn answer_words(ask: &Ask) -> String {
	let who = ask
		.answered_by()
		.and_then(|answerer| return answerer.name.as_deref())
		.unwrap_or("Another client");

	if let Ask::Question(question) = ask
		&& matches!(question.answer, Some(QuestionAnswer::Dismissed(_)))
	{
		return [who, " skipped it"].concat();
	}

	let answer = match ask {
		Ask::Permission(request) => request.selected_option.as_ref().and_then(|selected| {
			return request
				.options
				.iter()
				.find(|option| return option.identifier == *selected)
				.map(|option| return option.name.clone());
		}),
		Ask::Question(question) => question
			.answer
			.as_ref()
			.and_then(|answer| return question_answer_words(question, answer)),
	};

	let Some(answer) = answer else {
		return [who, " answered"].concat();
	};

	return [who, " answered: ", answer.as_str()].concat();
}

/// The words of the answer to a question.
fn question_answer_words(question: &Question, answer: &QuestionAnswer) -> Option<String> {
	return match answer {
		QuestionAnswer::Choice(choice) => {
			let QuestionInput::Choice(input) = &question.input else {
				return None;
			};

			let labels: Vec<&str> = input
				.options
				.iter()
				.filter(|option| return choice.options.contains(&option.identifier))
				.map(|option| return option.label.as_str())
				.collect();

			Some(labels.join(", "))
		}
		QuestionAnswer::Confirmation(confirmation) if confirmation.confirmed => Some("Yes".to_owned()),
		QuestionAnswer::Confirmation(_) => Some("No".to_owned()),
		QuestionAnswer::Text(text) => Some(text.text.split_whitespace().collect::<Vec<_>>().join(" ")),
		QuestionAnswer::Dismissed(_) | QuestionAnswer::Unknown(_) => None,
	};
}

/// The prefix of the keys of an ask in the view.
fn key_prefix(key: &AskKey) -> String {
	return match key {
		AskKey::Permission(request) => ["permission/", request.as_str()].concat(),
		AskKey::Question(question) => ["question/", question.as_str()].concat(),
	};
}

/// A permission request: what the agent wants to do, and a button for each option it offers, in its order. The first
/// option that allows is the primary one.
fn permission_card(state: &ShellState, request: &PermissionRequest, theme: &Theme) -> El {
	let key = AskKey::Permission(request.identifier.clone());
	let delivery = state.asks.get(&key).map(|form| return &form.delivery);
	let can_send = delivery.is_none_or(AnswerDelivery::can_send);
	let prefix = key_prefix(&key);

	let primary = request.options.iter().position(|option| {
		return matches!(option.kind, PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways);
	});

	let buttons = request.options.iter().enumerate().map(|(index, option)| {
		let answer = Answer::Permission { request: request.identifier.clone(), option: option.identifier.clone() };

		return button(option.name.as_str(), primary == Some(index))
			.disabled(!can_send)
			.on_press(move |state: &mut ShellState, _: &mut Tx| state.answer(answer.clone()))
			.build(theme)
			.key([prefix.as_str(), "/", option.identifier.as_str()].concat());
	});

	let actions = row().w_full().gap(theme.spacing.small).items_center().children(buttons);

	return card(&prefix, "Permission", &request.title, Some(threat_model_link(&prefix, theme)), theme)
		.child(actions)
		.children(delivery.and_then(|delivery| return delivery_line(&prefix, delivery, theme)));
}

/// A question of the agent: what it asks, the way to answer that its input calls for, and Skip, which tells the agent
/// that the person dismissed it.
fn question_card(state: &ShellState, question: &Question, theme: &Theme) -> El {
	let key = AskKey::Question(question.identifier.clone());
	let form = state.asks.get(&key);
	let delivery = form.map(|form| return &form.delivery);
	let can_send = delivery.is_none_or(AnswerDelivery::can_send);
	let prefix = key_prefix(&key);
	let part = |name: &str| return [prefix.as_str(), "/", name].concat();
	let colors = &theme.colors;

	let (input, actions) = match &question.input {
		QuestionInput::Choice(choice) if choice.multiple => {
			let picked = form.is_some_and(|form| return !form.picked.is_empty());
			let identifier = question.identifier.clone();
			let answer = Button::primary("Answer")
				.disabled(!can_send || !picked)
				.on_press(move |state: &mut ShellState, _: &mut Tx| state.answer_with_picks(&identifier))
				.build(theme)
				.key(part("answer"));

			(Some(checkboxes(question, choice, form, can_send, &prefix, theme)), vec![answer])
		}
		QuestionInput::Choice(choice) => (Some(option_rows(question, choice, can_send, &prefix, theme)), Vec::new()),
		QuestionInput::Confirmation(_) => {
			let confirm = |label: &str, confirmed: bool| {
				let answer = Answer::Question {
					question: question.identifier.clone(),
					answer: QuestionAnswer::Confirmation(ConfirmationAnswer { confirmed }),
				};

				return button(label, confirmed)
					.disabled(!can_send)
					.on_press(move |state: &mut ShellState, _: &mut Tx| state.answer(answer.clone()))
					.build(theme);
			};

			(None, vec![confirm("Yes", true).key(part("yes")), confirm("No", false).key(part("no"))])
		}
		QuestionInput::Text(input) => {
			let identifier = question.identifier.clone();
			let answer = Button::primary("Answer")
				.disabled(!can_send)
				.on_press(move |state: &mut ShellState, _: &mut Tx| state.answer_with_text(&identifier))
				.build(theme)
				.key(part("answer"));

			(Some(text_field(question, input, form, can_send, &prefix, theme)), vec![answer])
		}
		QuestionInput::Unknown(_) => {
			let words = text("This version of Jade cannot show this kind of question")
				.wrap()
				.font(theme.typography.body)
				.color(colors.text_secondary);

			(Some(words), Vec::new())
		}
	};

	let identifier = question.identifier.clone();
	let skip = Button::secondary("Skip")
		.disabled(!can_send)
		.on_press(move |state: &mut ShellState, _: &mut Tx| state.skip(&identifier))
		.build(theme)
		.key(part("skip"));

	let footer = row()
		.w_full()
		.gap(theme.spacing.small)
		.items_center()
		.children(actions)
		.child(el().grow(1.0))
		.child(skip);

	let detail = question.detail.as_ref().map(|detail| {
		return text(detail.as_str())
			.wrap()
			.font(theme.typography.body)
			.color(colors.text_secondary);
	});

	return card(&prefix, "Question", &question.title, None, theme)
		.children(detail)
		.children(input)
		.child(footer)
		.children(delivery.and_then(|delivery| return delivery_line(&prefix, delivery, theme)));
}

/// The options of a question that takes one: a row for each, which answers with it at once.
fn option_rows(question: &Question, choice: &ChoiceInput, can_send: bool, prefix: &str, theme: &Theme) -> El {
	let colors = &theme.colors;

	let rows = choice.options.iter().map(|option| {
		let answer = Answer::Question {
			question: question.identifier.clone(),
			answer: QuestionAnswer::Choice(ChoiceAnswer { options: vec![option.identifier.clone()], text: None }),
		};

		let description = distinct_description(option).map(|description| {
			return text(description)
				.wrap()
				.font(theme.typography.caption)
				.color(colors.text_secondary)
				.a11y_hidden();
		});

		let mut row = col()
			.key([prefix, "/option/", option.identifier.as_str()].concat())
			.role("button")
			.label(option.label.as_str())
			.w_full()
			.px(theme.spacing.medium)
			.py(theme.spacing.small)
			.gap(theme.spacing.extra_small)
			.radius(theme.radii.medium)
			.border(theme.sizes.divider, colors.border_subtle)
			.child(
				text(option.label.as_str())
					.wrap()
					.font(theme.typography.body)
					.color(label_color(can_send, theme))
					.a11y_hidden(),
			)
			.children(description);

		if let Some(description) = distinct_description(option) {
			row = row.description(description);
		}

		if !can_send {
			return row;
		}

		return row
			.hover_fill(colors.background_raised)
			.on_press(move |state: &mut ShellState, _: &mut Tx| state.answer(answer.clone()));
	});

	return col().w_full().gap(theme.spacing.extra_small).children(rows);
}

/// The options of a question that takes several: a box for each, which the Answer button sends together.
fn checkboxes(
	question: &Question,
	choice: &ChoiceInput,
	form: Option<&AskForm>,
	can_send: bool,
	prefix: &str,
	theme: &Theme,
) -> El {
	let boxes = choice.options.iter().map(|option| {
		let identifier = question.identifier.clone();
		let toggled = option.identifier.clone();
		let checked = form.is_some_and(|form| return form.picked.contains(&option.identifier));
		let mut checkbox = Checkbox::new(option.label.as_str(), checked)
			.disabled(!can_send)
			.on_toggle(move |state: &mut ShellState| state.toggle_pick(&identifier, &toggled));

		if let Some(description) = distinct_description(option) {
			checkbox = checkbox.description(description);
		}

		return checkbox
			.build(theme)
			.key([prefix, "/option/", option.identifier.as_str()].concat());
	});

	return col().w_full().gap(theme.spacing.small).children(boxes);
}

/// The field of a question answered with text, which starts with the text that the agent gives. Return answers.
fn text_field(
	question: &Question,
	input: &TextInput,
	form: Option<&AskForm>,
	can_send: bool,
	prefix: &str,
	theme: &Theme,
) -> El {
	let empty = TextEdit::default();
	let edit = form.map_or(&empty, |form| return &form.text);
	let placeholder = input.placeholder.as_deref().unwrap_or(TEXT_PLACEHOLDER);
	let editing = question.identifier.clone();
	let answering = question.identifier.clone();

	let field = PromptField::new(edit, placeholder)
		.read_only(!can_send)
		.on_edit(move |state: &mut ShellState| return Some(state.answer_text_mut(&editing)))
		.on_submit(move |state: &mut ShellState, _: &mut Tx| state.answer_with_text(&answering))
		.build(theme)
		.key([prefix, "/field"].concat());

	return col()
		.w_full()
		.px(theme.spacing.small)
		.py(theme.spacing.extra_small)
		.radius(theme.radii.medium)
		.border(theme.sizes.divider, theme.colors.border_default)
		.child(field);
}

/// The description of an option, unless it only repeats the label, as Claude Code's descriptions sometimes do.
fn distinct_description(option: &QuestionOption) -> Option<&str> {
	return option
		.description
		.as_deref()
		.filter(|description| return !description.trim().eq_ignore_ascii_case(option.label.trim()));
}

/// The label of an option, which steps back while an answer is on its way.
const fn label_color(can_send: bool, theme: &Theme) -> Color {
	if can_send {
		return theme.colors.text_primary;
	}

	return theme.colors.text_tertiary;
}

/// A button of an answer, on the accent when it is the primary one.
fn button(label: &str, primary: bool) -> Button {
	if primary {
		return Button::primary(label);
	}

	return Button::secondary(label);
}

/// A link at the end of the header of a permission card that opens the threat model in the browser. Its padding makes
/// it 24 points tall, the smallest target that WCAG allows at level AA.
fn threat_model_link(prefix: &str, theme: &Theme) -> El {
	let colors = &theme.colors;

	return row()
		.key([prefix, "/who-can-answer"].concat())
		.href(THREAT_MODEL_URL)
		.py(theme.spacing.extra_small)
		.items_center()
		.hover_group()
		.child(
			text("Who can answer this?")
				.font(theme.typography.caption)
				.color(colors.text_secondary)
				.group_color(colors.text_primary),
		);
}

/// The frame of an ask: the mark of a session that waits, what kind of ask it is with `aside` at the end of that
/// line, and what the agent asks.
fn card(key: &str, kind: &str, title: &str, aside: Option<El>, theme: &Theme) -> El {
	let colors = &theme.colors;

	let header = row()
		.w_full()
		.gap(theme.spacing.small)
		.items_center()
		.child(
			icon(&REICON_ALERT_CIRCLE_FILLED, theme.sizes.row_icon)
				.color(colors.warning.foreground)
				.a11y_hidden(),
		)
		.child(text(kind).font(theme.typography.caption).color(colors.text_secondary))
		.children(aside.map(|aside| return row().grow(1.0).justify_end().child(aside)));

	return col()
		.key(key)
		.role("group")
		.label([kind, ": ", title].concat())
		.w_full()
		.fill(colors.background_surface)
		.border(theme.sizes.divider, colors.border_default)
		.radius(theme.radii.large)
		.padding(theme.spacing.medium)
		.gap(theme.spacing.small)
		.child(header)
		.child(
			text(title)
				.key([key, "/title"].concat())
				.wrap()
				.font(theme.typography.body_emphasis)
				.color(colors.text_primary),
		);
}

/// A line under the buttons about the answer of this window: that it is on its way, or that the host did not take it
/// and why.
fn delivery_line(key: &str, delivery: &AnswerDelivery, theme: &Theme) -> Option<El> {
	let colors = &theme.colors;
	let line = |words: String, suffix: &str| {
		return text(words).key([key, suffix].concat()).wrap().font(theme.typography.caption);
	};

	return match delivery {
		AnswerDelivery::Sending => Some(line("Sending".to_owned(), "/sending").color(colors.text_tertiary)),
		AnswerDelivery::Refused(refusal) => Some(
			line(["Not sent: ", refusal.words.as_str()].concat(), "/not-sent")
				.role("alert")
				.color(colors.danger.foreground),
		),
		AnswerDelivery::Editing | AnswerDelivery::Sent => None,
	};
}
