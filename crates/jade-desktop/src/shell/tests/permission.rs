//! The permission requests and the questions of the open session, without a host: the scenarios "Answer" and
//! "Question" up to the intent that leaves the window, and "Answered elsewhere" from what the client says. The intents
//! are read from the outbox.

use jade_client::Ask;
use jade_client::AskKey;
use jade_client::SessionReading;
use jade_client::SessionStatus;
use jade_protocol::Answerer;
use jade_protocol::ChoiceAnswer;
use jade_protocol::ConfirmationAnswer;
use jade_protocol::DismissedAnswer;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::SessionIdentifier;
use jade_protocol::TextAnswer;
use rune::Key;
use rune::KeyEvent;
use rune::Mods;
use rune::Runtime;
use tokio::sync::mpsc;

use super::bottom;
use super::rect;
use super::right;
use super::runtime_with;
use super::same;
use super::tree;
use crate::host::CLIENT_NAME;
use crate::shell::Answer;
use crate::shell::Intent;
use crate::shell::Outbox;
use crate::shell::Refusal;
use crate::shell::Reply;
use crate::shell::ShellState;
use crate::shell::fixtures;
use crate::theme::Spacing;

/// The identifier of the recorded permission request.
const REQUEST: &str = "00000000-0000-4000-8000-000000000023";

/// The threat model of T-0028, on the main branch of the Documentation repository.
const THREAT_MODEL: &str = "https://github.com/JadeCommunity/Documentation/blob/main/threat-model.md";

fn window(state: ShellState) -> (Runtime<ShellState>, mpsc::UnboundedReceiver<Intent>) {
	let (outbox, intents) = Outbox::channel();

	return (runtime_with(ShellState { outbox, ..state }), intents);
}

fn session(runtime: &Runtime<ShellState>) -> SessionIdentifier {
	return runtime
		.state
		.open_session()
		.map(|open| return open.identifier.clone())
		.expect("a session is open");
}

fn sent(intents: &mut mpsc::UnboundedReceiver<Intent>) -> Vec<Intent> {
	let mut sent = Vec::new();

	while let Ok(intent) = intents.try_recv() {
		sent.push(intent);
	}

	return sent;
}

fn key(suffix: &str) -> String {
	return ["permission/", REQUEST, suffix].concat();
}

fn click(runtime: &mut Runtime<ShellState>, key: &str) {
	runtime.click(key);
	runtime.frame(0.0);
}

fn allow() -> Answer {
	return Answer::Permission {
		request: PermissionRequestIdentifier::new(REQUEST),
		option: PermissionOptionIdentifier::new("allow"),
	};
}

#[test]
fn permission_request_shows_what_the_agent_asks_and_its_options() {
	let (runtime, _) = window(fixtures::claude_code_permission_request());
	let tree = tree(&runtime);

	assert!(runtime.find(&key("")).is_some(), "the request has no card");
	assert!(tree.contains("Run touch marker.txt"));
	assert!(runtime.find(&key("/allow")).is_some());
	assert!(runtime.find(&key("/reject")).is_some());
}

#[test]
fn permission_request_sits_between_the_transcript_and_the_composer() {
	let (runtime, _) = window(fixtures::claude_code_permission_request());

	assert!(bottom(rect(&runtime, &key(""))) <= rect(&runtime, "composer")[1]);
	assert!(bottom(rect(&runtime, "session/body")) <= rect(&runtime, &key(""))[1]);
}

#[test]
fn permission_card_ends_its_header_with_a_link_that_asks_who_can_answer() {
	let (runtime, _) = window(fixtures::claude_code_permission_request());
	let link = rect(&runtime, &key("/who-can-answer"));
	let padding = Spacing::standard().medium;

	assert!(tree(&runtime).contains("Who can answer this?"));
	assert!(same(right(link), right(rect(&runtime, &key(""))) - padding), "the link does not end the header");
	assert!(bottom(link) <= rect(&runtime, &key("/title"))[1], "the link is not above what the agent asks");
	assert!(link[3] >= 24.0, "the link is smaller than the 24 points of WCAG level AA");
}

#[test]
fn permission_link_opens_the_threat_model_in_the_browser_and_answers_nothing() {
	let (mut runtime, mut intents) = window(fixtures::claude_code_permission_request());

	sent(&mut intents);
	click(&mut runtime, &key("/who-can-answer"));

	assert_eq!(runtime.take_url_requests(), [THREAT_MODEL]);
	assert_eq!(sent(&mut intents), Vec::<Intent>::new(), "the link sent an answer");
}

#[test]
fn permission_turn_that_waits_says_so_on_its_fold_line() {
	let (runtime, _) = window(fixtures::claude_code_permission_request());

	assert!(tree(&runtime).contains("Waiting for you, Create marker.txt in the working directory"));
}

#[test]
fn permission_click_sends_the_answer_with_that_option() {
	let (mut runtime, mut intents) = window(fixtures::claude_code_permission_request());

	sent(&mut intents);
	click(&mut runtime, &key("/allow"));

	assert_eq!(sent(&mut intents), [Intent::Answer { session: session(&runtime), answer: allow() }]);
}

#[test]
fn permission_buttons_wait_while_the_answer_is_on_its_way() {
	let (mut runtime, mut intents) = window(fixtures::claude_code_permission_request());

	sent(&mut intents);
	click(&mut runtime, &key("/allow"));
	sent(&mut intents);

	assert!(runtime.find(&key("/sending")).is_some());

	click(&mut runtime, &key("/reject"));
	runtime.update(|state, _| state.answer(allow()));

	assert_eq!(sent(&mut intents), Vec::<Intent>::new(), "a second answer left while the first was on its way");
}

#[test]
fn permission_refusal_shows_on_the_card_and_the_person_can_answer_again() {
	let (mut runtime, mut intents) = window(fixtures::claude_code_permission_request());
	let refusal = "The turn ended before this was answered";

	click(&mut runtime, &key("/allow"));
	sent(&mut intents);

	let identifier = session(&runtime);
	let ask = AskKey::Permission(PermissionRequestIdentifier::new(REQUEST));

	runtime.update(move |state, _| {
		state.receive(Reply::Answered { session: identifier, ask, result: Err(Refusal::new(refusal)) });
	});

	runtime.frame(0.0);

	assert!(tree(&runtime).contains(&["Not sent: ", refusal].concat()));

	click(&mut runtime, &key("/reject"));

	assert_eq!(sent(&mut intents).len(), 1);
}

#[test]
fn permission_card_closes_when_the_request_stops_waiting() {
	let (mut runtime, _) = window(fixtures::claude_code_permission_request());
	let identifier = session(&runtime);
	let mut answered = fixtures::permission_request();

	answered.permission_requests.clear();

	runtime.update(move |state, _| {
		state.show_reading(
			&identifier,
			SessionReading { state: Some(answered), status: SessionStatus::Ready, closed: Vec::new() },
		);
	});

	runtime.frame(0.0);

	assert!(runtime.find(&key("")).is_none(), "the card of a request that closed still shows");
}

/// The question that waits in the open session.
fn asked(runtime: &Runtime<ShellState>) -> QuestionIdentifier {
	return runtime
		.state
		.open_session()
		.and_then(|open| return open.reading.state.as_ref())
		.and_then(|state| return state.questions.first())
		.map(|question| return question.identifier.clone())
		.expect("a question waits");
}

fn part(question: &QuestionIdentifier, name: &str) -> String {
	return ["question/", question.as_str(), "/", name].concat();
}

fn answered_with(runtime: &Runtime<ShellState>, answer: QuestionAnswer) -> Intent {
	return Intent::Answer { session: session(runtime), answer: Answer::Question { question: asked(runtime), answer } };
}

fn picked(options: &[&str]) -> QuestionAnswer {
	let options = options
		.iter()
		.map(|option| return QuestionOptionIdentifier::new(*option))
		.collect();

	return QuestionAnswer::Choice(ChoiceAnswer { options, text: None });
}

#[test]
fn question_shows_apart_from_a_permission_request() {
	let (runtime, _) = window(fixtures::pi_choice_question());
	let question = asked(&runtime);
	let tree = tree(&runtime);

	assert!(runtime.find(&["question/", question.as_str()].concat()).is_some(), "the question has no card");
	assert!(tree.contains("Question: Which colour?"));
	assert!(!tree.contains("Permission"));
}

#[test]
fn question_with_three_options_sends_the_one_picked() {
	let (mut runtime, mut intents) = window(fixtures::pi_choice_question());
	let question = asked(&runtime);

	for (option, label) in [("0", "Red"), ("1", "Green"), ("2", "Blue")] {
		assert!(runtime.find(&part(&question, &["option/", option].concat())).is_some(), "{label} is not offered");
	}

	sent(&mut intents);
	click(&mut runtime, &part(&question, "option/1"));

	assert_eq!(sent(&mut intents), [answered_with(&runtime, picked(&["1"]))]);
	assert!(runtime.find(&part(&question, "sending")).is_some());

	click(&mut runtime, &part(&question, "option/2"));

	assert_eq!(sent(&mut intents), Vec::<Intent>::new(), "a second pick left while the first was on its way");
}

#[test]
fn question_with_several_answers_sends_the_ticked_options_in_the_order_of_the_question() {
	let (mut runtime, mut intents) = window(fixtures::claude_code_multiple_choice());
	let question = asked(&runtime);

	sent(&mut intents);
	click(&mut runtime, &part(&question, "option/1"));
	click(&mut runtime, &part(&question, "answer"));

	assert_eq!(sent(&mut intents), Vec::<Intent>::new(), "an answer with no option ticked left");

	click(&mut runtime, &part(&question, "option/1"));
	click(&mut runtime, &part(&question, "option/0"));
	click(&mut runtime, &part(&question, "answer"));

	assert_eq!(sent(&mut intents), [answered_with(&runtime, picked(&["0", "1"]))]);
}

#[test]
fn question_yes_or_no_sends_the_confirmation() {
	let (mut runtime, mut intents) = window(fixtures::pi_confirmation_question());
	let question = asked(&runtime);

	sent(&mut intents);
	click(&mut runtime, &part(&question, "no"));

	let declined = QuestionAnswer::Confirmation(ConfirmationAnswer { confirmed: false });

	assert_eq!(sent(&mut intents), [answered_with(&runtime, declined)]);
}

#[test]
fn question_with_text_sends_what_the_person_typed() {
	let (mut runtime, mut intents) = window(fixtures::pi_text_question());
	let question = asked(&runtime);

	sent(&mut intents);
	runtime.click(&part(&question, "field"));
	runtime.key(KeyEvent { key: Key::Text("Ada".to_owned()), mods: Mods::default() });
	runtime.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
	runtime.frame(0.0);

	let text = QuestionAnswer::Text(TextAnswer { text: "Ada".to_owned() });

	assert_eq!(sent(&mut intents), [answered_with(&runtime, text)]);
}

#[test]
fn question_with_several_lines_starts_with_the_text_of_the_agent() {
	let (mut runtime, mut intents) = window(fixtures::pi_editor_question());
	let question = asked(&runtime);

	sent(&mut intents);
	click(&mut runtime, &part(&question, "answer"));

	let text = QuestionAnswer::Text(TextAnswer { text: "First line\nSecond line".to_owned() });

	assert_eq!(sent(&mut intents), [answered_with(&runtime, text)]);
}

#[test]
fn question_skip_tells_the_agent_that_the_person_dismissed_it() {
	for fixture in [fixtures::pi_choice_question, fixtures::pi_confirmation_question, fixtures::pi_text_question] {
		let (mut runtime, mut intents) = window(fixture());
		let question = asked(&runtime);

		sent(&mut intents);
		click(&mut runtime, &part(&question, "skip"));

		assert_eq!(sent(&mut intents), [answered_with(&runtime, QuestionAnswer::Dismissed(DismissedAnswer {}))]);
	}
}

/// The recorded request as it closed: allowed by the client named `name`, or cancelled with no name.
fn closed_request(name: Option<&str>) -> Ask {
	let mut request = fixtures::permission_request().permission_requests.remove(0);

	request.status = PermissionRequestStatus::Cancelled;

	if let Some(name) = name {
		request.status = PermissionRequestStatus::Answered;
		request.selected_option = Some(PermissionOptionIdentifier::new("allow"));
		request.answered_by = Some(Answerer { name: Some(name.to_owned()) });
	}

	return Ask::Permission(request);
}

/// The client says that the request of the open session closed as `closed`.
fn close(runtime: &mut Runtime<ShellState>, closed: Ask) {
	let identifier = session(runtime);
	let mut state = fixtures::permission_request();

	state.permission_requests.clear();

	runtime.update(move |shell, _| {
		shell.show_reading(
			&identifier,
			SessionReading { state: Some(state), status: SessionStatus::Ready, closed: vec![closed] },
		);
	});

	runtime.frame(0.0);
}

fn refuse(runtime: &mut Runtime<ShellState>, words: &str) {
	let identifier = session(runtime);
	let ask = AskKey::Permission(PermissionRequestIdentifier::new(REQUEST));
	let refusal = Refusal::new(words);

	runtime.update(move |state, _| state.receive(Reply::Answered { session: identifier, ask, result: Err(refusal) }));
	runtime.frame(0.0);
}

#[test]
fn answered_elsewhere_closes_the_request_and_says_who_answered() {
	let (runtime, _) = window(fixtures::answered_elsewhere());

	assert!(runtime.find(&key("")).is_none(), "the card of a request that another client answered still shows");
	assert!(tree(&runtime).contains("Phone answered: Allow"));
}

#[test]
fn answered_elsewhere_note_goes_when_the_person_dismisses_it() {
	let (mut runtime, _) = window(fixtures::answered_elsewhere());

	click(&mut runtime, &key("/dismiss"));

	assert!(runtime.find(&key("/answered")).is_none());
}

#[test]
fn answered_elsewhere_after_the_host_refused_the_answer_of_this_window_says_who_answered() {
	let (mut runtime, _) = window(fixtures::claude_code_permission_request());

	click(&mut runtime, &key("/reject"));
	refuse(&mut runtime, "Someone answered this first");
	close(&mut runtime, closed_request(Some("Phone")));

	assert!(tree(&runtime).contains("Phone answered: Allow"));
}

#[test]
fn answered_here_closes_the_request_without_a_note() {
	let (mut runtime, _) = window(fixtures::claude_code_permission_request());

	click(&mut runtime, &key("/allow"));
	close(&mut runtime, closed_request(Some(CLIENT_NAME)));

	assert!(runtime.find(&key("")).is_none());
	assert!(runtime.find(&key("/answered")).is_none(), "the answer of this window has a note before the host replied");

	let identifier = session(&runtime);
	let ask = AskKey::Permission(PermissionRequestIdentifier::new(REQUEST));

	runtime.update(move |state, _| state.receive(Reply::Answered { session: identifier, ask, result: Ok(()) }));
	runtime.frame(0.0);

	assert!(runtime.find(&key("/answered")).is_none(), "the answer of this window has a note");
}

#[test]
fn cancelled_request_closes_without_a_note() {
	let (mut runtime, _) = window(fixtures::claude_code_permission_request());

	close(&mut runtime, closed_request(None));

	assert!(runtime.find(&key("")).is_none());
	assert!(runtime.find(&key("/answered")).is_none());
}

#[test]
fn answered_elsewhere_names_a_client_without_a_name_as_another_client() {
	let (mut runtime, _) = window(fixtures::claude_code_permission_request());
	let Ask::Permission(mut request) = closed_request(Some("Phone")) else {
		panic!("the closed request is a permission request");
	};

	request.answered_by = Some(Answerer { name: None });
	close(&mut runtime, Ask::Permission(request));

	assert!(tree(&runtime).contains("Another client answered: Allow"));
}

/// The description of each option of the question, for a screen reader, by the key of the option.
fn option_descriptions(runtime: &Runtime<ShellState>) -> Vec<(String, Option<String>)> {
	fn walk(node: &serde_json::Value, found: &mut Vec<(String, Option<String>)>) {
		if let Some(key) = node["key"].as_str().filter(|key| return key.contains("/option/")) {
			found.push((key.to_owned(), node["description"].as_str().map(str::to_owned)));
		}

		for child in node["children"].as_array().into_iter().flatten() {
			walk(child, found);
		}
	}

	let mut found = Vec::new();
	let tree: serde_json::Value =
		serde_json::from_str(&tree(runtime)).expect("the accessibility tree of the window is JSON");

	walk(&tree, &mut found);

	return found;
}

#[test]
fn question_option_whose_description_repeats_its_label_says_it_once() {
	let mut state = fixtures::claude_code_question();
	let identifier = session_of(&state);
	let mut snapshot = fixtures::question();

	for question in &mut snapshot.questions {
		if let QuestionInput::Choice(choice) = &mut question.input {
			choice.options[0].description = Some(choice.options[0].label.clone());
		}
	}

	state.show_reading(
		&identifier,
		SessionReading { state: Some(snapshot), status: SessionStatus::Ready, closed: Vec::new() },
	);

	let (runtime, _) = window(state);
	let descriptions: Vec<Option<String>> = option_descriptions(&runtime)
		.into_iter()
		.map(|(_, description)| return description)
		.collect();

	assert_eq!(descriptions, [None, Some("Choose blue as your preferred color.".to_owned())]);
}

fn session_of(state: &ShellState) -> SessionIdentifier {
	return state
		.open_session()
		.map(|open| return open.identifier.clone())
		.expect("a session is open");
}
