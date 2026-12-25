//! Permission requests and questions of the agent (T-0012): every client of
//! the session sees them, the first answer wins and reaches the agent, and
//! the other clients learn who answered.

use super::script::done;
use super::script::ends_turn;
use super::script::error_of;
use super::script::print;
use super::script::sets_message;
use super::script::texts_of;
use super::script::turns;
use super::support::Client;
use super::support::Fixture;
use jade_protocol::Answerer;
use jade_protocol::ChangeScope;
use jade_protocol::ChoiceAnswer;
use jade_protocol::ErrorObject;
use jade_protocol::PermissionContent;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PermissionRequestUpdate;
use jade_protocol::ProposedChange;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::QuestionUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// A script whose agent asks with a line of type `kind` on a prompt, then
/// echoes the line of the answer it gets and ends the turn.
fn asking(kind: &str) -> Value {
	return json!({
		"prompt": [print(&json!({ "type": kind }))],
		"answer": ["echo", done("turnEnded")],
	});
}

fn permission_answer(session: &SessionIdentifier, option: &str) -> Value {
	return json!({ "session": session, "request": "request", "option": option });
}

fn question_answer(session: &SessionIdentifier, answer: &Value) -> Value {
	return json!({ "session": session, "question": "question", "answer": answer });
}

fn named(name: &str) -> Answerer {
	return Answerer { name: Some(name.to_owned()) };
}

/// Reads updates until the permission request has `status`, and returns it.
async fn permission_request(client: &mut Client, status: PermissionRequestStatus) -> PermissionRequestUpdate {
	let updates = client
		.updates_until(|update| {
			return matches!(update, Update::SessionPermissionRequest(request) if request.status == status);
		})
		.await;

	let Some(Update::SessionPermissionRequest(request)) = updates.into_iter().last() else {
		panic!("the last update is the permission request");
	};

	return request;
}

/// Reads updates until the question has `status`, and returns it.
async fn question(client: &mut Client, status: QuestionStatus) -> QuestionUpdate {
	let updates = client
		.updates_until(|update| return matches!(update, Update::SessionQuestion(question) if question.status == status))
		.await;

	let Some(Update::SessionQuestion(question)) = updates.into_iter().last() else {
		panic!("the last update is the question");
	};

	return question;
}

/// What a client that connects to the host after a restart sees of the
/// session: its snapshot, and the error of an answer to the request that
/// waited.
async fn after_the_restart(fixture: &Fixture, session: &SessionIdentifier) -> (SessionSnapshot, ErrorObject) {
	let mut client = fixture.client_named("A").await;

	client.subscribe_from(&format!("session/{session}"), None).await;

	let Update::SessionSnapshot(snapshot) = client.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	let error = client
		.call("permission/answer", &permission_answer(session, "allow"))
		.await
		.expect_err("the request no longer waits");

	return (*snapshot, error);
}

/// The line that the agent read for the answer, which it echoes as its reply.
fn received(updates: &[Update]) -> Option<Value> {
	return texts_of(updates, "reply-0")
		.last()
		.map(|line| return serde_json::from_str(line).expect("the agent read a line of JSON"));
}

#[tokio::test]
async fn the_first_answer_reaches_the_agent_and_the_other_clients_learn_who_answered() {
	let fixture = Fixture::new(&asking("ask"));
	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	second.subscribe(&session.identifier).await;
	first.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut second, PermissionRequestStatus::Pending).await;

	first
		.call("permission/answer", &permission_answer(&session.identifier, "allow"))
		.await
		.expect("the first answer wins");

	let answered = permission_request(&mut second, PermissionRequestStatus::Answered).await;
	let updates = second.updates_until(ends_turn).await;
	let details = fixture.sessions.open(&session.identifier).expect("the session exists");

	assert_eq!(answered.answered_by, Some(named("A")));
	assert_eq!(answered.selected_option, Some(PermissionOptionIdentifier::new("allow")));
	assert_eq!(received(&updates), Some(json!({ "type": "answer", "request": "request", "option": "allow" })));
	assert_eq!(turns(&updates), [(TurnState::Running, None), (TurnState::Idle, Some(StopReason::TurnEnded))]);
	assert!(!details.waiting_for_person);
}

/// The person decides from the change itself. It is no diff of the transcript,
/// because nothing changed yet (T-0186).
#[tokio::test]
async fn every_client_sees_the_change_that_a_request_approves_and_no_diff_of_it() {
	let change = json!({ "type": "change", "path": "/work/notes.txt", "newText": "one\n", "scope": "wholeFile" });

	let fixture = Fixture::new(&json!({
		"prompt": [print(&json!({ "type": "ask", "detail": "Starts the notes", "content": [change] }))],
		"answer": ["echo", done("turnEnded")],
	}));

	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	first.prompt(&session.identifier, "Write it").await.expect("the prompt is sent");

	let asked = permission_request(&mut first, PermissionRequestStatus::Pending).await;

	let expected = [PermissionContent::Change(ProposedChange {
		path: "/work/notes.txt".to_owned(),
		old_text: None,
		new_text: "one\n".to_owned(),
		scope: ChangeScope::WholeFile,
		characters_left_out: None,
	})];

	second.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let Update::SessionSnapshot(snapshot) = second.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	assert_eq!(asked.detail.as_deref(), Some("Starts the notes"));
	assert_eq!(asked.content, expected);
	assert_eq!(snapshot.permission_requests[0].content, expected);

	first
		.call("permission/answer", &permission_answer(&session.identifier, "allow"))
		.await
		.expect("the first answer wins");

	let answered = permission_request(&mut second, PermissionRequestStatus::Answered).await;
	let updates = second.updates_until(ends_turn).await;
	let details = fixture.sessions.open(&session.identifier).expect("the session exists");

	assert_eq!(answered.content, []);
	assert!(!updates.iter().any(|update| return matches!(update, Update::SessionDiff(_))), "{updates:?}");
	assert_eq!((details.lines_added, details.lines_removed), (0, 0));
}

/// The names lose their ends, and each answer is still the one that the agent
/// offered (T-0206).
#[tokio::test]
async fn an_answer_whose_name_is_too_long_reaches_the_agent_as_the_one_it_offered() {
	let long = "a".repeat(5000);

	let options = json!([
		{ "identifier": "always", "name": long, "kind": "allowAlways" },
		{ "identifier": "reject", "name": long, "kind": "rejectOnce" },
	]);

	let fixture = Fixture::new(&json!({
		"prompt": [print(&json!({ "type": "ask", "detail": "b".repeat(200_000), "options": options }))],
		"answer": ["echo", done("turnEnded")],
	}));

	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");

	let asked = permission_request(&mut client, PermissionRequestStatus::Pending).await;
	let names = asked
		.options
		.iter()
		.map(|option| return (option.identifier.as_str(), option.name.ends_with('…'), option.characters_left_out))
		.collect::<Vec<_>>();

	assert_eq!(names, [("always", true, Some(907)), ("reject", true, Some(907))]);
	assert_eq!(asked.characters_left_out, Some(67_907));

	client
		.call("permission/answer", &permission_answer(&session.identifier, "reject"))
		.await
		.expect("the request takes the answer");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(received(&updates), Some(json!({ "type": "answer", "request": "request", "option": "reject" })));
}

/// Without some of the answers the person would choose among others than the
/// agent offered, so the session says why it ended instead (T-0206).
#[tokio::test]
async fn a_request_with_too_many_answers_ends_the_agent_with_an_error() {
	let options = (0..101)
		.map(|index| return json!({ "identifier": index.to_string(), "name": "Allow", "kind": "allowOnce" }))
		.collect::<Vec<_>>();

	let fixture = Fixture::new(&json!({ "prompt": [print(&json!({ "type": "ask", "options": options }))] }));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");

	let updates = client.updates_until(ends_turn).await;
	let error = updates.iter().find_map(error_of).expect("the session shows an error");

	assert!(error.message.contains("offers 101 answers, and a request takes at most 100"), "{}", error.message);
	assert!(
		!updates
			.iter()
			.any(|update| return matches!(update, Update::SessionPermissionRequest(_))),
		"{updates:?}"
	);
}

/// A path that is cut is the path of another file (T-0206).
#[tokio::test]
async fn a_change_of_a_path_that_is_too_long_ends_the_agent_and_asks_nobody() {
	let path = format!("/work/{}", "a".repeat(4096));
	let change = json!({ "type": "change", "path": path, "newText": "one\n", "scope": "wholeFile" });

	let fixture = Fixture::new(&json!({ "prompt": [print(&json!({ "type": "ask", "content": [change] }))] }));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client
		.prompt(&session.identifier, "Write it")
		.await
		.expect("the prompt is sent");

	let updates = client.updates_until(ends_turn).await;
	let error = updates.iter().find_map(error_of).expect("the session shows an error");

	assert!(error.message.contains("a path of 4102 bytes, and a path has at most 4096"), "{}", error.message);
	assert!(
		!updates
			.iter()
			.any(|update| return matches!(update, Update::SessionPermissionRequest(_))),
		"{updates:?}"
	);
}

#[tokio::test]
async fn a_second_answer_is_refused_because_the_request_was_answered() {
	let fixture = Fixture::new(&asking("ask"));
	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	first.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut first, PermissionRequestStatus::Pending).await;

	let answer = permission_answer(&session.identifier, "allow");

	first.call("permission/answer", &answer).await.expect("the first answer wins");

	let error = second
		.call("permission/answer", &answer)
		.await
		.expect_err("the request was answered");

	assert_eq!(error.code, error_code::PERMISSION_REQUEST_NOT_PENDING);
	assert_eq!(error.data.as_ref().map(|data| return &data["status"]), Some(&json!("answered")));
}

#[tokio::test]
async fn of_two_answers_at_once_one_wins() {
	let fixture = Fixture::new(&asking("ask"));
	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	first.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut first, PermissionRequestStatus::Pending).await;

	let answer = permission_answer(&session.identifier, "allow");
	let (from_first, from_second) =
		tokio::join!(first.call("permission/answer", &answer), second.call("permission/answer", &answer));

	let answered = permission_request(&mut first, PermissionRequestStatus::Answered).await;

	let (winner, refused) = match (from_first, from_second) {
		(Ok(_), Err(refused)) => ("A", refused),
		(Err(refused), Ok(_)) => ("B", refused),
		results => panic!("exactly one answer wins: {results:?}"),
	};

	assert_eq!(refused.code, error_code::PERMISSION_REQUEST_NOT_PENDING);
	assert_eq!(answered.answered_by, Some(named(winner)));
}

#[tokio::test]
async fn cancelling_the_turn_cancels_the_request_for_every_client_before_the_agent_stops() {
	// The agent takes a moment to stop, as a real one does.
	let fixture = Fixture::new(&json!({
		"prompt": [print(&json!({ "type": "ask" }))],
		"cancel": ["echo", { "sleep": 200 }, done("cancelled")],
	}));

	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	second.subscribe(&session.identifier).await;
	first.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut second, PermissionRequestStatus::Pending).await;

	second
		.call("session/cancel", &json!({ "session": session.identifier }))
		.await
		.expect("the turn is cancelled");

	let late = first
		.call("permission/answer", &permission_answer(&session.identifier, "allow"))
		.await
		.expect_err("the request was cancelled");

	let cancelled = permission_request(&mut second, PermissionRequestStatus::Cancelled).await;
	let updates = first.updates_until(ends_turn).await;

	let cancelled_at = updates.iter().position(|update| {
		return matches!(update, Update::SessionPermissionRequest(request) if request.status == PermissionRequestStatus::Cancelled);
	});

	let echoed_at = updates.iter().position(|update| return sets_message(update, "reply-0"));

	assert_eq!(cancelled.answered_by, None);
	assert_eq!(late.data.as_ref().map(|data| return &data["status"]), Some(&json!("cancelled")));
	assert!(matches!((cancelled_at, echoed_at), (Some(cancelled), Some(echoed)) if cancelled < echoed), "{updates:?}");
	assert_eq!(received(&updates), Some(json!({ "type": "cancel" })));
	assert_eq!(turns(&updates).last(), Some(&(TurnState::Idle, Some(StopReason::Cancelled))));
}

#[tokio::test]
async fn a_client_that_subscribes_later_receives_the_pending_request() {
	let fixture = Fixture::new(&asking("ask"));
	let mut first = fixture.client_named("A").await;
	let session = first.create("first").await;

	first.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut first, PermissionRequestStatus::Pending).await;

	let mut third = fixture.client_named("C").await;
	third.subscribe_from(&format!("session/{}", session.identifier), None).await;

	let Update::SessionSnapshot(snapshot) = third.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	let pending: Vec<_> = snapshot
		.permission_requests
		.iter()
		.map(|request| return (request.identifier.clone(), request.status.clone()))
		.collect();

	assert_eq!(pending, [(PermissionRequestIdentifier::new("request"), PermissionRequestStatus::Pending)]);
	assert_eq!(snapshot.turn.state, TurnState::WaitingForAnswer);
	assert!(snapshot.details.waiting_for_person);
}

#[tokio::test]
async fn the_first_answer_to_a_question_reaches_the_agent() {
	let fixture = Fixture::new(&asking("question"));
	let mut first = fixture.client_named("A").await;
	let mut second = fixture.client_named("B").await;
	let session = first.create("first").await;

	second.subscribe(&session.identifier).await;
	first.prompt(&session.identifier, "Ask me").await.expect("the prompt is sent");
	question(&mut second, QuestionStatus::Pending).await;

	let yes = json!({ "type": "choice", "options": ["yes"] });

	first
		.call("question/answer", &question_answer(&session.identifier, &yes))
		.await
		.expect("the first answer wins");

	let answered = question(&mut second, QuestionStatus::Answered).await;
	let updates = second.updates_until(ends_turn).await;

	let expected =
		QuestionAnswer::Choice(ChoiceAnswer { options: vec![QuestionOptionIdentifier::new("yes")], text: None });

	assert_eq!(answered.answered_by, Some(named("A")));
	assert_eq!(answered.answer, Some(expected));
	assert_eq!(received(&updates), Some(json!({ "type": "answer", "question": "question", "answer": yes })));
}

#[tokio::test]
async fn an_answer_that_does_not_fit_the_question_is_refused_and_the_question_still_waits() {
	let fixture = Fixture::new(&asking("question"));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Ask me").await.expect("the prompt is sent");
	question(&mut client, QuestionStatus::Pending).await;

	let misfits = [
		json!({ "type": "choice", "options": ["yes", "no"] }),
		json!({ "type": "choice", "options": ["maybe"] }),
		json!({ "type": "choice", "options": [] }),
		json!({ "type": "choice", "options": [], "text": "Later" }),
		json!({ "type": "choice", "options": ["yes"], "text": "Later" }),
		json!({ "type": "text", "text": "yes" }),
	];

	assert_refused(&mut client, &session.identifier, &misfits).await;

	client
		.call("question/answer", &question_answer(&session.identifier, &json!({ "type": "dismissed" })))
		.await
		.expect("dismissing fits any question");
}

#[tokio::test]
async fn a_question_that_takes_a_text_takes_it_in_place_of_an_option() {
	let misfits = [
		json!({ "type": "choice", "options": [] }),
		json!({ "type": "choice", "options": [], "text": "" }),
		json!({ "type": "choice", "options": [], "text": " \n" }),
		json!({ "type": "choice", "options": ["yes"], "text": "Later" }),
		json!({ "type": "text", "text": "Later" }),
	];

	let answer = json!({ "type": "choice", "options": [], "text": "Later" });

	assert_answered(&json!({ "type": "question", "takesText": true }), &misfits, &answer).await;
}

#[tokio::test]
async fn a_question_that_takes_several_options_takes_a_text_beside_them() {
	let misfits = [
		json!({ "type": "choice", "options": [] }),
		json!({ "type": "choice", "options": ["yes"], "text": " " }),
		json!({ "type": "choice", "options": ["maybe"], "text": "Later" }),
	];

	let question = json!({ "type": "question", "multiple": true, "takesText": true });

	for answer in [
		json!({ "type": "choice", "options": ["yes", "no"], "text": "Later" }),
		json!({ "type": "choice", "options": [], "text": "Later" }),
		json!({ "type": "choice", "options": ["yes", "no"] }),
	] {
		assert_answered(&question, &misfits, &answer).await;
	}
}

#[tokio::test]
async fn a_question_that_takes_several_options_and_no_text_refuses_one() {
	let misfits = [
		json!({ "type": "choice", "options": [] }),
		json!({ "type": "choice", "options": ["yes"], "text": "Later" }),
		json!({ "type": "choice", "options": [], "text": "Later" }),
	];

	let answer = json!({ "type": "choice", "options": ["yes"] });

	assert_answered(&json!({ "type": "question", "multiple": true }), &misfits, &answer).await;
}

/// Asks `question`, checks that the host refuses each of `misfits`, and that
/// the agent then gets `answer` as the client sent it.
async fn assert_answered(question_line: &Value, misfits: &[Value], answer: &Value) {
	let fixture = Fixture::new(&json!({
		"prompt": [print(question_line)],
		"answer": ["echo", done("turnEnded")],
	}));

	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Ask me").await.expect("the prompt is sent");
	question(&mut client, QuestionStatus::Pending).await;
	assert_refused(&mut client, &session.identifier, misfits).await;

	client
		.call("question/answer", &question_answer(&session.identifier, answer))
		.await
		.expect("the answer fits");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(received(&updates), Some(json!({ "type": "answer", "question": "question", "answer": answer })));
}

/// Checks that the host refuses each of `answers` as one that does not fit.
async fn assert_refused(client: &mut Client, session: &SessionIdentifier, answers: &[Value]) {
	for answer in answers {
		let error = client
			.call("question/answer", &question_answer(session, answer))
			.await
			.expect_err("the answer does not fit");

		assert_eq!(error.code, error_code::ANSWER_INVALID, "{answer}");
	}
}

#[tokio::test]
async fn an_answer_with_an_option_that_the_request_does_not_offer_is_refused() {
	let fixture = Fixture::new(&asking("ask"));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut client, PermissionRequestStatus::Pending).await;

	let unknown_option = client
		.call("permission/answer", &permission_answer(&session.identifier, "deny"))
		.await
		.expect_err("the request offers no such option");

	let unknown_request = client
		.call("permission/answer", &json!({ "session": session.identifier, "request": "other", "option": "allow" }))
		.await
		.expect_err("the session has no such request");

	assert_eq!(unknown_option.code, error_code::PERMISSION_OPTION_NOT_FOUND);
	assert_eq!(unknown_request.code, error_code::PERMISSION_REQUEST_NOT_FOUND);
}

#[tokio::test]
async fn a_request_that_waits_when_the_host_stops_no_longer_waits_after_the_restart() {
	let mut fixture = Fixture::new(&asking("ask"));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut client, PermissionRequestStatus::Pending).await;
	drop(client);

	fixture.restart().await;

	let (snapshot, error) = after_the_restart(&fixture, &session.identifier).await;

	assert_eq!(snapshot.permission_requests, []);
	assert_eq!(snapshot.turn.state, TurnState::Idle);
	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert!(!snapshot.details.waiting_for_person);
	assert_eq!(error.code, error_code::PERMISSION_REQUEST_NOT_PENDING);
	assert_eq!(error.data.as_ref().map(|data| return &data["status"]), Some(&json!("cancelled")));
}

#[tokio::test]
async fn a_request_that_waits_when_the_host_crashes_no_longer_waits_after_the_restart() {
	let mut fixture = Fixture::new(&asking("ask"));
	let mut client = fixture.client_named("A").await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");
	permission_request(&mut client, PermissionRequestStatus::Pending).await;
	drop(client);

	let crashed = fixture.crash_and_restart().await;
	let (snapshot, error) = after_the_restart(&fixture, &session.identifier).await;

	drop(crashed);

	assert_eq!(snapshot.permission_requests, []);
	assert_eq!(snapshot.turn.state, TurnState::Idle);
	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert!(!snapshot.details.waiting_for_person);
	assert_eq!(error.code, error_code::PERMISSION_REQUEST_NOT_PENDING);
	assert_eq!(error.data.as_ref().map(|data| return &data["status"]), Some(&json!("cancelled")));
}
