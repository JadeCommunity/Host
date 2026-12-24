use crate::action::Action;
use crate::command::Command;
use crate::session::Session;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::ContentBlock;
use jade_protocol::ModelChoice;
use jade_protocol::PlanEntry;
use jade_protocol::PlanEntryIdentifier;
use jade_protocol::PlanEntryPriority;
use jade_protocol::PlanEntryStatus;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswer;
use jade_protocol::SelectValue;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::ToolCallStatus;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;

fn started() -> Session {
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), None, None);

	return session;
}

fn prompt(session: &mut Session) -> Vec<Action> {
	return session.on_command(Command::Prompt(vec![PromptContent::Text(TextContent::new("Hello"))]));
}

fn assistant(content: &Value) -> String {
	return json!({ "type": "assistant", "message": { "id": "msg_1", "content": content } }).to_string();
}

fn assistant_text(text: &str) -> String {
	return assistant(&json!([{ "type": "text", "text": text }]));
}

fn result(fields: &Value) -> String {
	let mut frame = json!({ "type": "result", "subtype": "success", "is_error": false });

	if let (Some(frame), Some(fields)) = (frame.as_object_mut(), fields.as_object()) {
		frame.extend(fields.clone());
	}

	return frame.to_string();
}

fn tool_result(tool: &str, text: &str, is_error: bool) -> String {
	return json!({
		"type": "user",
		"message": { "content": [{ "type": "tool_result", "tool_use_id": tool, "content": text, "is_error": is_error }] },
	})
	.to_string();
}

fn can_use_tool(request: &str, tool: &str, input: &Value) -> String {
	return json!({
		"type": "control_request",
		"request_id": request,
		"request": { "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": "toolu_1" },
	})
	.to_string();
}

fn message_text(actions: &[Action]) -> Option<String> {
	return actions.iter().find_map(|action| {
		let Action::Emit(Update::SessionMessage(update)) = action else {
			return None;
		};

		return match update.content.as_deref() {
			Some([ContentBlock::Text(text)]) => Some(text.text.clone()),
			_ => None,
		};
	});
}

/// The reasons of the turns that the actions end, which are none when the agent gave none.
fn end_turns(actions: &[Action]) -> Vec<Option<StopReason>> {
	return actions
		.iter()
		.filter_map(|action| {
			return match action {
				Action::EndTurn(reason) => Some(reason.clone()),
				_ => None,
			};
		})
		.collect();
}

fn select(value: &str) -> ConfigurationOptionValue {
	return ConfigurationOptionValue::Select(SelectValue { value: value.to_owned() });
}

#[test]
fn a_line_that_is_not_json_gives_no_action_and_the_lines_after_it_still_translate() {
	let mut session = started();
	prompt(&mut session);

	assert_eq!(session.on_output("this is not JSON"), []);
	assert_eq!(session.on_output(""), []);
	assert_eq!(session.on_output("[1, 2, 3]"), []);

	let actions = session.on_output(&assistant_text("Still here"));

	assert_eq!(message_text(&actions).as_deref(), Some("Still here"));
}

#[test]
fn a_frame_of_an_unknown_kind_gives_no_action_and_the_lines_after_it_still_translate() {
	let mut session = started();
	prompt(&mut session);

	assert_eq!(session.on_output(r#"{"type":"rate_limit_event","anything":1}"#), []);
	assert_eq!(session.on_output(r#"{"type":"system","subtype":"hook_started"}"#), []);
	assert_eq!(session.on_output(r#"{"no":"type"}"#), []);
	assert_eq!(session.on_output(r#"{"type":"assistant","message":5}"#), []);

	let actions = session.on_output(&assistant_text("After the unknown frames"));

	assert_eq!(message_text(&actions).as_deref(), Some("After the unknown frames"));
}

#[test]
fn a_process_that_exits_in_the_middle_of_a_turn_ends_the_turn_as_the_agent_ending() {
	let mut session = started();
	prompt(&mut session);

	assert_eq!(session.on_exit(), [Action::EndTurn(Some(StopReason::AgentExited))]);
}

#[test]
fn a_process_that_exits_while_a_permission_waits_ends_its_tool_call_as_cancelled() {
	let mut session = started();
	prompt(&mut session);

	let bash = json!({ "command": "touch marker.txt" });
	session.on_output(&assistant(&json!([{ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": bash }])));
	session.on_output(&can_use_tool("request-1", "Bash", &bash));

	let actions = session.on_exit();

	let [Action::Emit(Update::SessionToolCall(update)), Action::EndTurn(Some(StopReason::AgentExited))] =
		actions.as_slice()
	else {
		panic!("the end of the tool call and of the turn: {actions:?}");
	};

	assert_eq!(update.tool_call.to_string(), "toolu_1");
	assert_eq!(update.status, Some(ToolCallStatus::Cancelled));
}

#[test]
fn a_process_that_exits_while_a_tool_runs_ends_its_tool_call_as_cancelled() {
	let mut session = started();
	prompt(&mut session);

	let bash = json!({ "command": "sleep 30" });
	session.on_output(&assistant(&json!([{ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": bash }])));

	let actions = session.on_exit();

	let [Action::Emit(Update::SessionToolCall(update)), Action::EndTurn(Some(StopReason::AgentExited))] =
		actions.as_slice()
	else {
		panic!("the end of the tool call and of the turn: {actions:?}");
	};

	assert_eq!(update.tool_call.to_string(), "toolu_1");
	assert_eq!(update.status, Some(ToolCallStatus::Cancelled));
}

#[test]
fn a_process_that_exits_between_turns_ends_nothing() {
	let mut session = started();

	assert_eq!(session.on_exit(), []);
}

#[test]
fn cancel_without_a_running_turn_does_nothing() {
	let mut session = started();

	assert_eq!(session.on_command(Command::Cancel), []);
}

#[test]
fn a_prompt_after_a_cancel_gets_its_own_turn_and_the_old_one_is_dropped() {
	let mut session = started();
	prompt(&mut session);
	session.on_command(Command::Cancel);
	prompt(&mut session);

	assert_eq!(session.on_output(&assistant_text("From the cancelled turn")), []);
	assert_eq!(session.on_output(&result(&json!({ "is_error": true, "terminal_reason": "aborted_streaming" }))), []);

	let actions = session.on_output(&assistant_text("From the new turn"));

	assert_eq!(message_text(&actions).as_deref(), Some("From the new turn"));

	let actions = session.on_output(&result(&json!({ "terminal_reason": "completed", "stop_reason": "end_turn" })));

	assert_eq!(end_turns(&actions), [Some(StopReason::TurnEnded)]);
}

#[test]
fn a_new_session_has_no_resume_argument_and_a_resumed_one_has_it() {
	let launch = Session::new("session-1").start(None, Vec::new(), None, None);

	assert!(!launch.arguments.iter().any(|argument| return argument == "--resume"));
	assert!(
		launch
			.arguments
			.windows(2)
			.any(|pair| return pair == ["--output-format", "stream-json"])
	);

	assert!(
		launch
			.arguments
			.windows(2)
			.any(|pair| return pair == ["--input-format", "stream-json"])
	);

	let launch = Session::new("session-1").start(Some("abc"), Vec::new(), None, None);

	assert_eq!(launch.arguments[launch.arguments.len() - 2..], ["--resume", "abc"]);
}

#[test]
fn a_session_on_a_picked_model_starts_claude_code_on_it_with_its_effort() {
	let choice = ModelChoice { model: "haiku".to_owned(), effort: Some("low".to_owned()) };
	let launch = Session::new("session-1").start(None, Vec::new(), Some(&choice), None);

	assert_eq!(launch.arguments[launch.arguments.len() - 4..], ["--model", "haiku", "--effort", "low"]);
}

#[test]
fn a_session_on_the_default_model_starts_claude_code_without_a_model() {
	let choice = ModelChoice { model: "default".to_owned(), effort: None };
	let launch = Session::new("session-1").start(None, Vec::new(), Some(&choice), None);
	let plain = Session::new("session-1").start(None, Vec::new(), None, None);

	assert_eq!(launch.arguments, plain.arguments);
}

#[test]
fn the_picked_model_is_the_current_one_once_claude_code_lists_its_models() {
	let choice = ModelChoice { model: "haiku".to_owned(), effort: None };
	let mut session = Session::new("session-1");
	session.start(None, Vec::new(), Some(&choice), None);

	let initialize = json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": {
			"models": [
				{ "value": "default", "resolvedModel": "model-a" },
				{ "value": "haiku", "resolvedModel": "model-b" },
			],
			"current_permission_mode": "default",
		} },
	});

	let actions = session.on_output(&initialize.to_string());

	let [Action::Emit(Update::SessionConfigurationOptions(update))] = actions.as_slice() else {
		panic!("the options: {actions:?}");
	};

	assert!(matches!(
		&update.configuration_options[0].control,
		jade_protocol::ConfigurationOptionControl::Select(select) if select.current_value == "haiku"
	));
}

#[test]
fn the_launch_turns_the_plan_tools_on() {
	for agent_session in [None, Some("abc")] {
		let launch = Session::new("session-1").start(agent_session, Vec::new(), None, None);

		assert_eq!(
			launch.environment.get("CLAUDE_CODE_ENABLE_TODO_TOOLS").map(String::as_str),
			Some("1"),
			"{agent_session:?}"
		);
	}
}

#[test]
fn a_todo_list_becomes_a_plan() {
	let mut session = started();
	prompt(&mut session);

	let todos = json!({ "todos": [
		{ "content": "Write the test", "status": "completed", "activeForm": "Writing the test" },
		{ "content": "Write the code", "status": "in_progress", "activeForm": "Writing the code" },
		{ "content": "Run the checks", "status": "pending", "activeForm": "Running the checks" },
	] });

	let actions = session
		.on_output(&assistant(&json!([{ "type": "tool_use", "id": "toolu_1", "name": "TodoWrite", "input": todos }])));

	let plan = actions
		.iter()
		.find_map(|action| {
			let Action::Emit(Update::SessionPlan(plan)) = action else {
				return None;
			};

			return Some(plan);
		})
		.expect("a plan");

	let entries: Vec<(&str, &PlanEntryStatus)> = plan
		.entries
		.iter()
		.map(|entry| return (entry.content.as_str(), &entry.status))
		.collect();

	assert_eq!(
		entries,
		[
			("Write the test", &PlanEntryStatus::Completed),
			("Write the code", &PlanEntryStatus::Running),
			("Run the checks", &PlanEntryStatus::Pending),
		]
	);
}

/// A step of a plan as the tests read it: Claude Code's number for it, its
/// subject and its status.
type Step<'a> = (Option<&'a str>, &'a str, PlanEntryStatus);

/// A session of Claude Code that resumes with the plan that the host stored.
fn resumed(plan: &[Step]) -> Session {
	let entries = plan
		.iter()
		.map(|(identifier, content, status)| {
			return PlanEntry {
				identifier: identifier.map(PlanEntryIdentifier::new),
				content: (*content).to_owned(),
				priority: PlanEntryPriority::Medium,
				status: status.clone(),
			};
		})
		.collect();

	let mut session = Session::new("session-1");
	session.start(Some("claude-session-1"), entries, None, None);
	prompt(&mut session);

	return session;
}

/// Claude Code calls the task tool `tool` with `input`, and the call returns
/// `result`. Gives the plan that the session shows then.
fn call_task_tool(
	session: &mut Session,
	tool: &str,
	input: &Value,
	result: &str,
) -> Vec<(Option<String>, String, PlanEntryStatus)> {
	session.on_output(&assistant(&json!([{ "type": "tool_use", "id": "toolu_1", "name": tool, "input": input }])));

	let actions = session.on_output(&tool_result("toolu_1", result, false));

	let plan = actions
		.iter()
		.find_map(|action| {
			let Action::Emit(Update::SessionPlan(plan)) = action else {
				return None;
			};

			return Some(plan);
		})
		.expect("a plan");

	return plan
		.entries
		.iter()
		.map(|entry| {
			let identifier = entry
				.identifier
				.as_ref()
				.map(|identifier| return identifier.as_str().to_owned());

			return (identifier, entry.content.clone(), entry.status.clone());
		})
		.collect();
}

fn step(identifier: &str, content: &str, status: PlanEntryStatus) -> (Option<String>, String, PlanEntryStatus) {
	return (Some(identifier.to_owned()), content.to_owned(), status);
}

#[test]
fn a_resumed_plan_applies_an_update_of_a_task_made_before_the_restart() {
	let mut session = resumed(&[
		(Some("1"), "Write one", PlanEntryStatus::Completed),
		(Some("2"), "Write two", PlanEntryStatus::Pending),
	]);

	let plan = call_task_tool(
		&mut session,
		"TaskUpdate",
		&json!({ "taskId": "2", "status": "completed" }),
		"Updated task #2 status",
	);

	assert_eq!(
		plan,
		[step("1", "Write one", PlanEntryStatus::Completed), step("2", "Write two", PlanEntryStatus::Completed)]
	);
}

#[test]
fn a_task_created_after_a_resume_comes_after_the_resumed_plan() {
	let mut session = resumed(&[
		(Some("1"), "Write one", PlanEntryStatus::Completed),
		(Some("2"), "Write two", PlanEntryStatus::Completed),
	]);

	let plan = call_task_tool(
		&mut session,
		"TaskCreate",
		&json!({ "subject": "Write three", "description": "Write the word three" }),
		"Task #3 created successfully: Write three",
	);

	assert_eq!(
		plan,
		[
			step("1", "Write one", PlanEntryStatus::Completed),
			step("2", "Write two", PlanEntryStatus::Completed),
			step("3", "Write three", PlanEntryStatus::Pending),
		]
	);
}

/// Claude Code numbers its tasks for good, so after task 1 was deleted the
/// first step is task 2.
#[test]
fn a_resumed_plan_finds_a_task_by_its_number_after_a_deletion() {
	let mut session = resumed(&[
		(Some("2"), "Write two", PlanEntryStatus::Pending),
		(Some("3"), "Write three", PlanEntryStatus::Pending),
	]);

	let plan = call_task_tool(
		&mut session,
		"TaskUpdate",
		&json!({ "taskId": "2", "status": "completed" }),
		"Updated task #2 status",
	);

	assert_eq!(
		plan,
		[step("2", "Write two", PlanEntryStatus::Completed), step("3", "Write three", PlanEntryStatus::Pending)]
	);
}

#[test]
fn a_resumed_plan_stored_without_numbers_numbers_its_tasks_by_position() {
	let mut session =
		resumed(&[(None, "Write one", PlanEntryStatus::Completed), (None, "Write two", PlanEntryStatus::Pending)]);

	let plan = call_task_tool(
		&mut session,
		"TaskUpdate",
		&json!({ "taskId": "2", "status": "completed" }),
		"Updated task #2 status",
	);

	assert_eq!(
		plan,
		[step("1", "Write one", PlanEntryStatus::Completed), step("2", "Write two", PlanEntryStatus::Completed)]
	);
}

#[test]
fn a_resumed_plan_is_not_shown_again_when_the_session_starts() {
	let entries = vec![PlanEntry {
		identifier: Some(PlanEntryIdentifier::new("1")),
		content: "Write one".to_owned(),
		priority: PlanEntryPriority::Medium,
		status: PlanEntryStatus::Completed,
	}];

	let launch = Session::new("session-1").start(Some("claude-session-1"), entries, None, None);

	assert!(
		!launch
			.actions
			.iter()
			.any(|action| return matches!(action, Action::Emit(Update::SessionPlan(_)))),
		"{:?}",
		launch.actions
	);
}

#[test]
fn a_failed_tool_call_is_marked_failed_and_makes_no_diff() {
	let mut session = started();
	prompt(&mut session);

	let write = json!([{ "type": "tool_use", "id": "toolu_1", "name": "Write", "input": { "file_path": "/work/a.txt", "content": "x" } }]);
	session.on_output(&assistant(&write));

	let actions = session.on_output(&tool_result("toolu_1", "No space left", true));

	assert_eq!(actions.len(), 1);

	let Action::Emit(Update::SessionToolCall(update)) = &actions[0] else {
		panic!("a tool call update");
	};

	assert_eq!(update.status, Some(ToolCallStatus::Failed));
}

#[test]
fn text_and_thinking_of_one_message_replace_its_content_whole() {
	let mut session = started();
	prompt(&mut session);

	session.on_output(&assistant(&json!([{ "type": "thinking", "thinking": "Let me think", "signature": "s" }])));

	let actions = session.on_output(&assistant_text("The answer"));

	let Some(Action::Emit(Update::SessionMessage(update))) = actions.first() else {
		panic!("a message update");
	};

	assert_eq!(
		update.content,
		Some(vec![
			ContentBlock::Thinking(TextContent::new("Let me think")),
			ContentBlock::Text(TextContent::new("The answer")),
		])
	);
}

#[test]
fn the_frames_of_a_subagent_are_left_out() {
	let mut session = started();
	prompt(&mut session);

	let frame = json!({
		"type": "assistant",
		"parent_tool_use_id": "toolu_9",
		"message": { "id": "msg_2", "content": [{ "type": "text", "text": "From a subagent" }] },
	});

	assert_eq!(session.on_output(&frame.to_string()), []);
}

#[test]
fn a_call_with_several_questions_goes_back_to_claude_code_when_each_has_an_answer() {
	let mut session = started();
	prompt(&mut session);

	let input = json!({ "questions": [
		{ "question": "Which fruit?", "header": "Fruit", "multiSelect": true, "options": [
			{ "label": "Apple", "description": "Red" }, { "label": "Pear", "description": "Green" }, { "label": "Plum", "description": "Purple" } ] },
		{ "question": "Which drink?", "header": "Drink", "multiSelect": false, "options": [
			{ "label": "Tea", "description": "Hot" }, { "label": "Water", "description": "Cold" } ] },
	] });

	let asked = session.on_output(&can_use_tool("request-1", "AskUserQuestion", &input));

	assert_eq!(asked.len(), 2);
	assert!(asked.iter().all(|action| return matches!(action, Action::AskQuestion(_))));

	let first = QuestionAnswer::Choice(jade_protocol::ChoiceAnswer {
		options: vec![
			jade_protocol::QuestionOptionIdentifier::new("0"),
			jade_protocol::QuestionOptionIdentifier::new("2"),
		],
		text: Some("Fig".to_owned()),
	});

	let actions = session.on_command(Command::AnswerQuestion { question: "request-1:0".to_owned(), answer: first });

	assert_eq!(actions, [], "Claude Code waits for the second answer");

	let second = QuestionAnswer::Choice(jade_protocol::ChoiceAnswer {
		options: Vec::new(),
		text: Some("Coffee, but only before noon".to_owned()),
	});

	let actions = session.on_command(Command::AnswerQuestion { question: "request-1:1".to_owned(), answer: second });

	let [Action::Write(frame)] = actions.as_slice() else {
		panic!("the answers go back: {actions:?}");
	};

	assert_eq!(
		frame.pointer("/response/response/updatedInput/answers"),
		Some(&json!({ "Which fruit?": "Apple, Plum, Fig", "Which drink?": "Coffee, but only before noon" }))
	);
}

#[test]
fn dismissing_a_question_refuses_the_tool_call() {
	let mut session = started();
	prompt(&mut session);

	let input = json!({ "questions": [{ "question": "Which?", "header": "", "multiSelect": false, "options": [{ "label": "A", "description": "" }] }] });
	session.on_output(&can_use_tool("request-1", "AskUserQuestion", &input));

	let dismissed = QuestionAnswer::Dismissed(jade_protocol::DismissedAnswer {});
	let actions = session.on_command(Command::AnswerQuestion { question: "request-1:0".to_owned(), answer: dismissed });

	let [Action::Write(frame)] = actions.as_slice() else {
		panic!("the refusal goes back: {actions:?}");
	};

	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("deny")));
}

#[test]
fn an_answer_to_a_request_that_does_not_exist_does_nothing() {
	let mut session = started();
	prompt(&mut session);

	let answer = Command::AnswerPermission { request: "nothing".to_owned(), option: "allow".to_owned() };

	assert_eq!(session.on_command(answer), []);

	let answer = Command::AnswerQuestion {
		question: "nothing:0".to_owned(),
		answer: QuestionAnswer::Text(jade_protocol::TextAnswer { text: "x".to_owned() }),
	};

	assert_eq!(session.on_command(answer), []);
}

#[test]
fn an_option_that_the_request_did_not_offer_leaves_the_request_waiting() {
	let mut session = started();
	prompt(&mut session);
	session.on_output(&can_use_tool("request-1", "Bash", &json!({ "command": "ls" })));

	let wrong = Command::AnswerPermission { request: "request-1".to_owned(), option: "maybe".to_owned() };

	assert_eq!(session.on_command(wrong), []);

	let right = Command::AnswerPermission { request: "request-1".to_owned(), option: "allow".to_owned() };

	assert!(matches!(session.on_command(right).first(), Some(Action::Write(_))));
}

#[test]
fn refusing_a_request_for_an_unseen_tool_call_adds_no_tool_call() {
	let mut session = started();
	prompt(&mut session);
	session.on_output(&can_use_tool("request-1", "Bash", &json!({ "command": "ls" })));

	let refuse = Command::AnswerPermission { request: "request-1".to_owned(), option: "reject".to_owned() };
	let actions = session.on_command(refuse);

	let [Action::Write(frame)] = actions.as_slice() else {
		panic!("only the refusal goes to Claude Code: {actions:?}");
	};

	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("deny")));
}

#[test]
fn allowing_a_request_for_an_unseen_tool_call_adds_no_tool_call() {
	let mut session = started();
	prompt(&mut session);
	session.on_output(&can_use_tool("request-1", "Bash", &json!({ "command": "ls" })));

	let allow = Command::AnswerPermission { request: "request-1".to_owned(), option: "allow".to_owned() };
	let actions = session.on_command(allow);

	let [Action::Write(frame)] = actions.as_slice() else {
		panic!("only the permission goes to Claude Code: {actions:?}");
	};

	assert_eq!(frame.pointer("/response/response/behavior"), Some(&json!("allow")));
}

#[test]
fn a_change_that_claude_code_refuses_sends_the_options_again_with_the_value_that_holds() {
	let mut session = started();
	let initialize = json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": {
			"models": [{ "value": "default", "displayName": "Default", "resolvedModel": "model-a" }],
			"current_permission_mode": "default",
		} },
	});

	session.on_output(&initialize.to_string());

	let actions =
		session.on_command(Command::ChangeConfiguration { option: "model".to_owned(), value: select("bogus") });

	assert!(matches!(actions.as_slice(), [Action::Write(_)]));

	let refusal = json!({
		"type": "control_response",
		"response": { "subtype": "error", "request_id": "jade-2", "error": "unsupported model" },
	});

	let actions = session.on_output(&refusal.to_string());

	let [Action::Emit(Update::SessionConfigurationOptions(update))] = actions.as_slice() else {
		panic!("the options again: {actions:?}");
	};

	let model = update
		.configuration_options
		.iter()
		.find(|option| return option.identifier.as_str() == "model");

	assert!(matches!(
		model.map(|option| return &option.control),
		Some(jade_protocol::ConfigurationOptionControl::Select(select)) if select.current_value == "default"
	));
}

#[test]
fn an_option_or_a_value_that_the_plugin_does_not_know_asks_nothing() {
	let mut session = started();

	let unknown = Command::ChangeConfiguration { option: "temperature".to_owned(), value: select("1") };

	assert_eq!(session.on_command(unknown), []);

	let boolean = ConfigurationOptionValue::Boolean(jade_protocol::BooleanValue { value: true });

	assert_eq!(session.on_command(Command::ChangeConfiguration { option: "model".to_owned(), value: boolean }), []);
}

#[test]
fn the_result_names_why_the_turn_ended() {
	let cases = [
		(json!({ "terminal_reason": "completed", "stop_reason": "end_turn" }), Some(StopReason::TurnEnded)),
		(json!({ "stop_reason": "max_tokens" }), Some(StopReason::LimitReached)),
		(json!({ "subtype": "error_max_turns", "is_error": true }), Some(StopReason::LimitReached)),
		(json!({ "stop_reason": "refusal" }), Some(StopReason::Refused)),
		(json!({ "is_error": true, "terminal_reason": "aborted_tools" }), Some(StopReason::Cancelled)),
		(json!({ "subtype": "error_during_execution", "is_error": true }), None),
	];

	for (fields, expected) in cases {
		let mut session = started();
		prompt(&mut session);

		let actions = session.on_output(&result(&fields));

		assert_eq!(end_turns(&actions), [expected], "{fields}");
	}
}

#[test]
fn a_result_that_no_prompt_asked_for_closes_nothing() {
	let mut session = started();

	assert_eq!(session.on_output(&result(&json!({}))), []);
}

#[test]
fn a_permission_mode_that_claude_code_changes_by_itself_updates_the_option() {
	let mut session = started();

	let initialize = json!({
		"type": "control_response",
		"response": { "subtype": "success", "request_id": "jade-1", "response": { "models": [], "current_permission_mode": "plan" } },
	});

	session.on_output(&initialize.to_string());

	let status = json!({ "type": "system", "subtype": "status", "status": null, "permissionMode": "acceptEdits" });
	let actions = session.on_output(&status.to_string());

	let [Action::Emit(Update::SessionConfigurationOptions(update))] = actions.as_slice() else {
		panic!("the options again: {actions:?}");
	};

	assert!(matches!(
		&update.configuration_options[0].control,
		jade_protocol::ConfigurationOptionControl::Select(select) if select.current_value == "acceptEdits"
	));

	assert_eq!(session.on_output(&status.to_string()), [], "the same mode again changes nothing");
}
