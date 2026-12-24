use super::recording::Step;
use super::recording::actions;
use super::recording::line_step;
use super::recording::play;
use super::recording::play_until;
use super::recording::start_launch;
use crate::action::Action;
use crate::command::Command;
use jade_protocol::ChoiceAnswer;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ContentBlock;
use jade_protocol::MessageRole;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionInput;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::ToolCallStatus;
use jade_protocol::Update;
use serde_json::json;

fn text(value: &str) -> ContentBlock {
	return ContentBlock::Text(TextContent::new(value));
}

/// The tool call updates of the actions, as the identifier and the status.
fn tool_call_statuses(actions: &[&Action]) -> Vec<(String, ToolCallStatus)> {
	return actions
		.iter()
		.filter_map(|action| {
			let Action::Emit(Update::SessionToolCall(update)) = action else {
				return None;
			};

			return Some((update.tool_call.to_string(), update.status.clone()?));
		})
		.collect();
}

fn running(identifier: &str) -> (String, ToolCallStatus) {
	return (identifier.to_owned(), ToolCallStatus::Running);
}

#[test]
fn replay_turns_text_a_tool_call_and_its_result_into_updates() {
	let steps = play("reply-with-tool");
	let actions = actions(&steps);

	assert_eq!(tool_call_statuses(&actions), [running("toolu_01"), ("toolu_01".to_owned(), ToolCallStatus::Completed)]);

	let first = actions
		.iter()
		.find_map(|action| {
			let Action::Emit(Update::SessionToolCall(update)) = action else {
				return None;
			};

			return Some(update);
		})
		.expect("a tool call update");

	assert_eq!(first.title.as_deref(), Some("Print hi via echo"));

	let chunks: Vec<&str> = actions
		.iter()
		.filter_map(|action| {
			let Action::Emit(Update::SessionMessageChunk(chunk)) = action else {
				return None;
			};

			let ContentBlock::Text(text) = &chunk.content else {
				return None;
			};

			return Some(text.text.as_str());
		})
		.collect();

	assert_eq!(chunks.concat(), "The command `echo hi` printed: `hi`");

	let message = actions
		.iter()
		.find_map(|action| {
			let Action::Emit(Update::SessionMessage(update)) = action else {
				return None;
			};

			return Some(update);
		})
		.expect("a message update");

	assert_eq!(message.role, MessageRole::Assistant);
	assert_eq!(message.content, Some(vec![text("The command `echo hi` printed: `hi`")]));
}

#[test]
fn replay_ends_the_turn_with_its_stop_reason_after_the_usage() {
	let steps = play("reply-with-tool");
	let actions = actions(&steps);
	let last = actions.len() - 1;

	assert_eq!(actions[last], &Action::EndTurn(Some(StopReason::TurnEnded)));

	let Action::Emit(Update::SessionUsage(update)) = actions[last - 1] else {
		panic!("the usage comes before the end of the turn");
	};

	assert_eq!(update.usage.context_window, Some(1_000_000));
	assert!(update.usage.used_tokens.is_some_and(|tokens| return tokens > 0));
	assert_eq!(update.usage.cost.as_ref().map(|cost| return cost.currency.as_str()), Some("USD"));
}

#[test]
fn replay_names_the_session_and_reports_the_model_and_the_permission_mode() {
	let steps = play("reply-with-tool");
	let actions = actions(&steps);

	let options = actions
		.iter()
		.filter(|action| return matches!(action, Action::Emit(Update::SessionConfigurationOptions(_))))
		.count();

	assert_eq!(options, 2, "after initialize, and when the init frame names another model");

	let named = actions.iter().any(|action| {
		return matches!(action, Action::Emit(Update::SessionDetails(details)) if details.agent_session.is_some());
	});

	assert!(named, "the init frame gives the session of Claude Code");
}

#[test]
fn permission_prompt_becomes_a_permission_request_and_the_answer_lets_the_command_run() {
	let steps = play("permission-allowed");
	let asked = line_step(&steps, "control_request");

	let request = asked
		.actions
		.iter()
		.find_map(|action| {
			let Action::AskPermission(request) = action else {
				return None;
			};

			return Some(request);
		})
		.expect("a permission request");

	assert_eq!(request.title, "Run touch marker.txt");
	assert_eq!(request.status, PermissionRequestStatus::Pending);
	assert_eq!(request.tool_call.as_ref().map(ToString::to_string).as_deref(), Some("toolu_01"));
	assert_eq!(
		request
			.options
			.iter()
			.map(|option| return option.kind.clone())
			.collect::<Vec<_>>(),
		[PermissionOptionKind::AllowOnce, PermissionOptionKind::RejectOnce]
	);

	assert!(
		!asked
			.actions
			.iter()
			.any(|action| return matches!(action, Action::Write(_) | Action::AskQuestion(_)))
	);

	let answer = steps
		.iter()
		.find(|step| return step.event.pointer("/command/answerPermission").is_some())
		.expect("the person answers");

	let Some(Action::Write(frame)) = answer.actions.first() else {
		panic!("the answer is written first");
	};

	assert_eq!(frame.pointer("/response/request_id"), Some(&json!(request.identifier.as_str())));
	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("allow")));
	assert_eq!(
		frame.pointer("/response/response/updatedInput/command"),
		Some(&json!("touch marker.txt")),
		"the command that Claude Code asked about runs as it was"
	);
}

#[test]
fn refusing_a_permission_request_denies_the_tool_and_cancels_its_tool_call() {
	let steps = play("permission-refused");
	let actions = actions(&steps);

	let denied = actions.iter().any(|action| {
		return matches!(action, Action::Write(frame) if frame.pointer("/response/response/behavior") == Some(&json!("deny")));
	});

	assert!(denied);

	let cancelled = ("toolu_01".to_owned(), ToolCallStatus::Cancelled);

	assert_eq!(
		tool_call_statuses(&actions),
		[running("toolu_01"), ("toolu_01".to_owned(), ToolCallStatus::Pending), cancelled.clone(), cancelled]
	);
}

#[test]
fn question_becomes_a_question_with_its_options_and_no_permission_request() {
	let steps = play("question");
	let asked = line_step(&steps, "control_request");

	let [Action::AskQuestion(question)] = asked.actions.as_slice() else {
		panic!("one question and nothing else: {:?}", asked.actions);
	};

	assert_eq!(question.title, "Which color do you prefer?");

	let QuestionInput::Choice(choice) = &question.input else {
		panic!("a choice");
	};

	assert_eq!(
		choice
			.options
			.iter()
			.map(|option| return option.label.as_str())
			.collect::<Vec<_>>(),
		["Red", "Blue"]
	);

	assert!(!choice.multiple);
	assert!(choice.takes_text);

	let answer = steps
		.iter()
		.find(|step| return step.event.pointer("/command/answerQuestion").is_some())
		.expect("the person answers");

	let [Action::Write(frame)] = answer.actions.as_slice() else {
		panic!("the answer goes back to Claude Code: {:?}", answer.actions);
	};

	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("allow")));
	assert_eq!(
		frame.pointer("/response/response/updatedInput/answers"),
		Some(&json!({ "Which color do you prefer?": "Blue" }))
	);
}

/// The recording ends with an option that the person picked. The documentation
/// of the Agent SDK puts a text of the person in the same place.
#[test]
fn recorded_question_takes_an_answer_in_the_words_of_the_person() {
	let steps = play("question");

	let Some(Action::AskQuestion(question)) = line_step(&steps, "control_request").actions.first() else {
		panic!("a question");
	};

	let mut session = play_until("question", "/command/answerQuestion");

	let actions = session.on_command(Command::AnswerQuestion {
		question: question.identifier.to_string(),
		answer: QuestionAnswer::Choice(ChoiceAnswer { options: Vec::new(), text: Some("Dark green".to_owned()) }),
	});

	let [Action::Write(frame)] = actions.as_slice() else {
		panic!("the answer goes back to Claude Code: {actions:?}");
	};

	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("allow")));
	assert_eq!(
		frame.pointer("/response/response/updatedInput/answers"),
		Some(&json!({ "Which color do you prefer?": "Dark green" }))
	);
}

#[test]
fn edits_become_diffs_and_the_tasks_become_a_plan() {
	let steps = play("edits-and-plan");
	let actions = actions(&steps);

	let diffs: Vec<(Option<&str>, &str)> = actions
		.iter()
		.filter_map(|action| {
			let Action::Emit(Update::SessionDiff(diff)) = action else {
				return None;
			};

			return Some((diff.old_text.as_deref(), diff.new_text.as_str()));
		})
		.collect();

	assert_eq!(diffs, [(None, "one"), (Some("one"), "two")]);

	let plans: Vec<Vec<(&str, String)>> = actions
		.iter()
		.filter_map(|action| {
			let Action::Emit(Update::SessionPlan(plan)) = action else {
				return None;
			};

			return Some(
				plan.entries
					.iter()
					.map(|entry| return (entry.content.as_str(), entry.status.to_string()))
					.collect(),
			);
		})
		.collect();

	assert_eq!(plans.len(), 4);
	assert_eq!(plans[0], [("Create notes.txt", "pending".to_owned())]);
	assert_eq!(plans[3], [("Create notes.txt", "completed".to_owned()), ("Edit notes.txt", "completed".to_owned())]);
}

#[test]
fn a_two_step_task_becomes_a_plan_with_both_steps() {
	let steps = play("two-step-plan");

	let plan = actions(&steps)
		.into_iter()
		.rev()
		.find_map(|action| {
			let Action::Emit(Update::SessionPlan(plan)) = action else {
				return None;
			};

			return Some(plan);
		})
		.expect("the session reports a plan");

	let entries: Vec<(&str, String)> = plan
		.entries
		.iter()
		.map(|entry| return (entry.content.as_str(), entry.status.to_string()))
		.collect();

	assert_eq!(
		entries,
		[("Write the word one", "completed".to_owned()), ("Write the word two", "completed".to_owned())]
	);
}

/// Claude Code resumes a session whose first task is done, and marks the
/// second one done without listing its tasks first (T-0068).
#[test]
fn a_resumed_session_keeps_its_plan() {
	let steps = play("resumed-plan");

	let plan = actions(&steps)
		.into_iter()
		.rev()
		.find_map(|action| {
			let Action::Emit(Update::SessionPlan(plan)) = action else {
				return None;
			};

			return Some(plan);
		})
		.expect("the session reports a plan");

	let entries: Vec<(&str, String)> = plan
		.entries
		.iter()
		.map(|entry| return (entry.content.as_str(), entry.status.to_string()))
		.collect();

	assert_eq!(
		entries,
		[("Write the word one", "completed".to_owned()), ("Write the word two", "completed".to_owned())]
	);
}

#[test]
fn the_search_that_loads_the_task_tools_shows_no_tool_call() {
	let steps = play("two-step-plan");

	let search = steps
		.iter()
		.filter_map(|step| return step.event.pointer("/line/message/content/0"))
		.find(|content| return content["name"] == "ToolSearch")
		.and_then(|content| return content["id"].as_str())
		.expect("Claude Code loads its task tools");

	let shown = tool_call_statuses(&actions(&steps));

	assert_ne!(shown, []);
	assert!(shown.iter().all(|(identifier, _)| return identifier != search), "{shown:?}");
}

#[test]
fn cancel_writes_the_interrupt_ends_the_turn_as_cancelled_and_drops_the_rest_of_the_turn() {
	let steps = play("cancelled");

	let cancel = steps
		.iter()
		.position(|step| return step.event.get("command") == Some(&json!("cancel")))
		.expect("the person cancels");

	let [Action::Write(frame), Action::EndTurn(Some(StopReason::Cancelled))] = steps[cancel].actions.as_slice() else {
		panic!("the interrupt and the end of the turn: {:?}", steps[cancel].actions);
	};

	assert_eq!(frame.pointer("/request/subtype"), Some(&json!("interrupt")));

	let rest = &steps[cancel + 1..];

	assert!(!rest.is_empty());
	assert!(rest.iter().all(|step| return step.actions.is_empty()), "the result of the cancelled turn closes nothing");
}

/// Claude Code withdraws a permission request that waits when the turn is
/// cancelled, so it needs no answer to it, and takes the next prompt (T-0012).
/// The tool call that waited ends as cancelled (T-0062).
#[test]
fn cancelled_while_asking_ends_the_tool_call_as_cancelled_and_the_next_prompt_runs() {
	let steps = play("cancelled-while-asking");

	let asked = line_step(&steps, "control_request");
	let is_command = |step: &Step| return step.event.get("command").is_some();
	let cancel = steps
		.iter()
		.position(|step| return step.event.get("command") == Some(&json!("cancel")))
		.expect("the person cancels");

	let next_prompt = cancel + 1 + steps[cancel + 1..].iter().position(is_command).expect("another prompt");

	let [
		Action::Write(frame),
		Action::Emit(Update::SessionToolCall(waited)),
		Action::EndTurn(Some(StopReason::Cancelled)),
	] = steps[cancel].actions.as_slice()
	else {
		panic!("the interrupt, the end of the tool call and the end of the turn: {:?}", steps[cancel].actions);
	};

	let withdrawn = steps[cancel + 1..next_prompt]
		.iter()
		.any(|step| return step.event.pointer("/line/type") == Some(&json!("control_cancel_request")));

	let next_turn = actions(&steps[next_prompt..]);

	assert!(
		asked
			.actions
			.iter()
			.any(|action| return matches!(action, Action::AskPermission(_)))
	);

	assert_eq!(frame.pointer("/request/subtype"), Some(&json!("interrupt")));
	assert_eq!(waited.tool_call.to_string(), "toolu_01");
	assert_eq!(
		tool_call_statuses(&actions(&steps[..next_prompt])),
		[
			running("toolu_01"),
			("toolu_01".to_owned(), ToolCallStatus::Pending),
			("toolu_01".to_owned(), ToolCallStatus::Cancelled),
		]
	);

	assert!(withdrawn, "Claude Code withdraws the request that waited");
	assert!(steps[cancel + 1..next_prompt].iter().all(|step| return step.actions.is_empty()));
	assert!(matches!(next_turn.last(), Some(Action::EndTurn(Some(StopReason::TurnEnded)))), "{next_turn:?}");
}

#[test]
fn cancelled_while_running_ends_the_tool_call_as_cancelled_and_the_next_prompt_runs() {
	let steps = play("cancelled-while-running");

	let is_command = |step: &Step| return step.event.get("command").is_some();
	let cancel = steps
		.iter()
		.position(|step| return step.event.get("command") == Some(&json!("cancel")))
		.expect("the person cancels");

	let next_prompt = cancel + 1 + steps[cancel + 1..].iter().position(is_command).expect("another prompt");

	let [
		Action::Write(frame),
		Action::Emit(Update::SessionToolCall(stopped)),
		Action::EndTurn(Some(StopReason::Cancelled)),
	] = steps[cancel].actions.as_slice()
	else {
		panic!("the interrupt, the end of the tool call and the end of the turn: {:?}", steps[cancel].actions);
	};

	let started = steps[..cancel]
		.iter()
		.any(|step| return step.event.pointer("/line/subtype") == Some(&json!("task_started")));

	let next_turn = actions(&steps[next_prompt..]);

	assert!(started, "the command runs when the person cancels");
	assert_eq!(frame.pointer("/request/subtype"), Some(&json!("interrupt")));
	assert_eq!(stopped.tool_call.to_string(), "toolu_01");
	assert_eq!(
		tool_call_statuses(&actions(&steps[..next_prompt])),
		[
			running("toolu_01"),
			("toolu_01".to_owned(), ToolCallStatus::Pending),
			("toolu_01".to_owned(), ToolCallStatus::Running),
			("toolu_01".to_owned(), ToolCallStatus::Cancelled),
		]
	);

	assert!(steps[cancel + 1..next_prompt].iter().all(|step| return step.actions.is_empty()));
	assert!(matches!(next_turn.last(), Some(Action::EndTurn(Some(StopReason::TurnEnded)))), "{next_turn:?}");
}

#[test]
fn a_session_that_is_not_signed_in_tells_the_host_and_leaves_the_end_of_the_turn_to_it() {
	let steps = play("not-signed-in");
	let signed_out = line_step(&steps, "assistant");

	let [Action::SignInRequired(hint)] = signed_out.actions.as_slice() else {
		panic!("only the sign-in, with no message, no end of the turn and no stop: {:?}", signed_out.actions);
	};

	assert!(hint.contains("claude auth login"), "{hint}");
	assert!(line_step(&steps, "result").actions.is_empty(), "nothing ends the turn twice");
}

/// The current value of a select option, in the update that the step made.
fn current_value(step: &Step, option: &str) -> Option<String> {
	return step.actions.iter().find_map(|action| {
		let Action::Emit(Update::SessionConfigurationOptions(update)) = action else {
			return None;
		};

		let found = update
			.configuration_options
			.iter()
			.find(|candidate| return candidate.identifier.as_str() == option)?;

		return match &found.control {
			ConfigurationOptionControl::Select(select) => Some(select.current_value.clone()),
			_ => None,
		};
	});
}

#[test]
fn the_settings_of_the_session_change_when_claude_code_accepts_them() {
	let steps = play("settings-and-title");

	let answers: Vec<&Step> = steps
		.iter()
		.filter(|step| return step.event.pointer("/line/type") == Some(&json!("control_response")))
		.collect();

	assert_eq!(current_value(answers[0], "permissionMode").as_deref(), Some("default"));
	assert_eq!(current_value(answers[1], "permissionMode").as_deref(), Some("acceptEdits"));
	assert_eq!(current_value(answers[2], "model").as_deref(), Some("sonnet"));
}

#[test]
fn the_title_of_the_session_comes_from_claude_code() {
	let steps = play("settings-and-title");

	let title = steps.iter().flat_map(|step| return step.actions.iter()).find_map(|action| {
		let Action::Emit(Update::SessionDetails(details)) = action else {
			return None;
		};

		return details.title.clone();
	});

	assert_eq!(title.as_deref(), Some("Jade Test Title"));
}

#[test]
fn a_resumed_session_resumes_with_the_identifier_of_claude_code() {
	let arguments = start_launch("resumed").arguments;

	assert_eq!(arguments[arguments.len() - 2..], ["--resume", "00000000-0000-4000-8000-000000000001"]);

	let steps = play("resumed");

	let renamed = actions(&steps)
		.iter()
		.any(|action| return matches!(action, Action::Emit(Update::SessionDetails(_))));

	assert!(!renamed, "the session keeps its identifier");
}
