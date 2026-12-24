use super::recording::Replay;
use super::recording::emitted;
use super::recording::replay;
use super::recording::written;
use crate::driver::Action;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ContentBlock;
use jade_protocol::QuestionInput;
use jade_protocol::StopReason;
use jade_protocol::ToolCallStatus;
use jade_protocol::Update;
use serde_json::json;

const RECORDINGS: [&str; 9] = [
	"text-and-tool-call",
	"edit-and-write",
	"cancel",
	"retry-after-error",
	"retry-exhausted",
	"not-signed-in",
	"configuration",
	"extension-dialogs",
	"resumed-configuration",
];

fn end_turns(replay: &Replay) -> Vec<&Option<StopReason>> {
	return replay
		.actions()
		.filter_map(|action| {
			return match action {
				Action::EndTurn(reason) => Some(reason),
				_ => None,
			};
		})
		.collect();
}

fn notices(replay: &Replay) -> Vec<String> {
	return replay
		.actions()
		.filter_map(|action| {
			return match action {
				Action::Emit(update) => match update.as_ref() {
					Update::SessionMessage(message) if message.message.as_str().starts_with("error-") => {
						message.content.as_ref()
					}
					_ => None,
				},
				_ => None,
			};
		})
		.flatten()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) => Some(text.text.clone()),
				_ => None,
			};
		})
		.collect();
}

#[test]
fn recordings_replay_to_the_updates_they_expect() {
	for name in RECORDINGS {
		replay(name).verify();
	}
}

#[test]
fn recorded_session_with_text_and_a_tool_call_ends_with_the_stop_reason() {
	let replay = replay("text-and-tool-call");

	let completed = replay.actions().filter_map(emitted).any(|update| {
		return matches!(update, Update::SessionToolCall(call) if call.status == Some(ToolCallStatus::Completed));
	});

	assert!(completed, "the tool call completes");
	assert_eq!(replay.steps.last().expect("a step").actions(), [Action::EndTurn(Some(StopReason::TurnEnded))]);
	assert_eq!(end_turns(&replay).len(), 1);
}

#[test]
fn the_commands_that_the_driver_writes_are_the_ones_pi_accepted_when_the_sessions_were_recorded() {
	for name in RECORDINGS {
		let replay = replay(name);

		assert_eq!(replay.writes(), replay.recorded_inputs(), "{name}");
	}
}

#[test]
fn turn_stays_running_after_agent_end_until_agent_settled() {
	for name in ["retry-after-error", "retry-exhausted"] {
		let replay = replay(name);

		let agent_ends = replay
			.steps
			.iter()
			.filter(|step| return step.record_type().as_deref() == Some("agent_end"))
			.count();
		assert!(agent_ends >= 2, "{name}: Pi retries, so it ends more than one run");

		let ending: Vec<_> = replay
			.steps
			.iter()
			.filter(|step| return step.actions().iter().any(|action| return matches!(action, Action::EndTurn(_))))
			.collect();

		assert_eq!(ending.len(), 1, "{name}");
		assert_eq!(ending[0].record_type().as_deref(), Some("agent_settled"), "{name}");
	}
}

#[test]
fn retry_that_succeeds_shows_no_error_and_one_that_gives_up_shows_the_error_of_pi() {
	assert_eq!(notices(&replay("retry-after-error")), Vec::<String>::new());

	let notices = notices(&replay("retry-exhausted"));

	assert_eq!(notices.len(), 1);
	assert!(notices[0].contains("529"), "{}", notices[0]);
}

#[test]
fn select_dialog_becomes_a_question_and_the_answer_goes_back_with_its_identifier() {
	let replay = replay("extension-dialogs");

	let question = replay
		.actions()
		.find_map(|action| {
			return match action {
				Action::AskQuestion(question) => Some(question),
				_ => None,
			};
		})
		.expect("a question");

	let QuestionInput::Choice(choice) = &question.input else {
		panic!("a select is a choice");
	};

	let labels: Vec<&str> = choice.options.iter().map(|option| return option.label.as_str()).collect();

	assert_eq!(labels, ["Red", "Green", "Blue"]);
	assert!(!choice.takes_text, "a select takes one of its options");

	let responses: Vec<_> = replay
		.writes()
		.into_iter()
		.filter(|write| return write["type"] == "extension_ui_response")
		.collect();

	assert_eq!(
		responses[0],
		json!({ "type": "extension_ui_response", "id": question.identifier.as_str(), "value": "Green" })
	);
}

#[test]
fn all_four_dialogs_of_an_extension_become_questions_and_the_command_that_handled_them_ends_the_turn() {
	let replay = replay("extension-dialogs");

	let questions = replay
		.actions()
		.filter(|action| return matches!(action, Action::AskQuestion(_)))
		.count();

	assert_eq!(questions, 4);
	assert_eq!(end_turns(&replay), [&Some(StopReason::TurnEnded)]);
}

#[test]
fn cancel_writes_abort_and_the_turn_ends_cancelled_when_pi_settles() {
	let replay = replay("cancel");

	let cancel = replay
		.steps
		.iter()
		.find(|step| return step.command() == Some(json!("cancel")))
		.expect("a cancel command");

	let [Action::Write(bytes)] = cancel.actions() else {
		panic!("the cancel command writes only abort: {:?}", cancel.actions());
	};

	assert_eq!(written(bytes)["type"], "abort");
	assert_eq!(end_turns(&replay), [&Some(StopReason::Cancelled)]);
}

#[test]
fn failed_command_shows_the_error_text_of_pi_and_the_turn_is_not_affected() {
	let replay = replay("configuration");

	assert_eq!(notices(&replay), ["Model not found: example/no-such-model"]);
	assert_eq!(end_turns(&replay), Vec::<&Option<StopReason>>::new());
}

#[test]
fn model_and_thinking_level_become_configuration_options() {
	let replay = replay("configuration");

	let updates: Vec<_> = replay
		.actions()
		.filter_map(|action| {
			return match emitted(action) {
				Some(Update::SessionConfigurationOptions(update)) => Some(update),
				_ => None,
			};
		})
		.collect();

	let last = updates.last().expect("configuration options");
	let identifiers: Vec<&str> = last
		.configuration_options
		.iter()
		.map(|option| return option.identifier.as_str())
		.collect();

	assert_eq!(identifiers, ["model", "thinkingLevel"]);
}

/// The person had the model Thinker on low, and the defaults of Pi are another
/// model on high. The host sets both options again and sends the prompt at
/// once (T-0154).
#[test]
fn resumed_session_goes_on_with_its_thinking_level_and_not_with_the_default_of_pi() {
	let replay = replay("resumed-configuration");

	let levels: Vec<String> = replay
		.actions()
		.filter_map(|action| {
			let Some(Update::SessionConfigurationOptions(update)) = emitted(action) else {
				return None;
			};

			return update.configuration_options.iter().find_map(|option| {
				return match &option.control {
					ConfigurationOptionControl::Select(select) if option.identifier.as_str() == "thinkingLevel" => {
						Some(select.current_value.clone())
					}
					_ => None,
				};
			});
		})
		.collect();

	assert_eq!(levels.last().map(String::as_str), Some("low"), "{levels:?}");
	assert_eq!(end_turns(&replay), [&Some(StopReason::TurnEnded)]);
}

#[test]
fn not_signed_in_shows_the_error_of_pi_and_tells_the_host_that_it_needs_a_sign_in() {
	let replay = replay("not-signed-in");

	let notices = notices(&replay);

	assert_eq!(notices.len(), 1);
	assert!(notices[0].contains("No API key found"), "the error text of Pi is there: {}", notices[0]);

	let last = replay.steps.last().expect("a step");

	let [Action::Emit(_), Action::SignInRequired(hint)] = last.actions() else {
		panic!("the error of Pi and the sign-in, with no end of the turn and no stop: {:?}", last.actions());
	};

	assert!(hint.contains("/login"), "the hint says how to sign in: {hint}");
}
