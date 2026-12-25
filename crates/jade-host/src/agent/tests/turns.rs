use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::script::sets_message;
use super::script::text;
use super::script::texts_of;
use super::script::turns;
use super::support::Fixture;
use jade_protocol::MessageRole;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::json;

#[tokio::test]
async fn a_prompt_streams_the_reply_of_the_agent() {
	let script = json!({ "prompt": [text("Hel"), text("lo"), text(" there"), done("turnEnded")] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let result = client
		.prompt(&session.identifier, "Say hello")
		.await
		.expect("the prompt is sent");
	let result: SessionPromptResult = serde_json::from_value(result).expect("the result decodes");

	let updates = client.updates_until(ends_turn).await;

	let prompt = updates.iter().find_map(|update| {
		return match update {
			Update::SessionMessage(message) if message.role == MessageRole::User => Some(message.message.clone()),
			_ => None,
		};
	});

	assert_eq!(prompt, Some(result.message));
	assert_eq!(texts_of(&updates, "reply-0"), ["Hel", "Hello", "Hello there"]);
	assert_eq!(turns(&updates), [(TurnState::Running, None), (TurnState::Idle, Some(StopReason::TurnEnded))]);
}

#[tokio::test]
async fn the_agent_session_state_follows_the_turn() {
	let fixture = Fixture::new(&json!({ "prompt": [text("Hi"), done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Hi").await.expect("the prompt is sent");

	let mut updates = client.updates_until(ends_turn).await;
	updates.push(client.next_update().await);

	let states: Vec<SessionState> = updates
		.into_iter()
		.filter_map(|update| {
			return match update {
				Update::SessionDetails(details) => details.state,
				_ => None,
			};
		})
		.collect();

	assert_eq!(states, [SessionState::Working, SessionState::Active]);
}

#[tokio::test]
async fn the_lines_of_the_agent_reach_the_plugin_in_order() {
	let pieces: Vec<String> = (0..200).map(|index| return format!("{index},")).collect();
	let mut steps: Vec<_> = pieces.iter().map(|piece| return text(piece)).collect();
	steps.push(done("turnEnded"));

	let fixture = Fixture::new(&json!({ "prompt": steps }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Count").await.expect("the prompt is sent");

	let texts = texts_of(&client.updates_until(ends_turn).await, "reply-0");
	let expected: Vec<String> = (1..=pieces.len()).map(|count| return pieces[..count].concat()).collect();

	assert_eq!(texts, expected);
}

#[tokio::test]
async fn a_line_separator_inside_a_string_keeps_the_agent_line_whole() {
	let script = json!({ "prompt": [text("one\u{2028}two\u{2029}three"), done("turnEnded")] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client
		.prompt(&session.identifier, "Separate")
		.await
		.expect("the prompt is sent");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(texts_of(&updates, "reply-0"), ["one\u{2028}two\u{2029}three"]);
}

#[tokio::test]
async fn a_prompt_during_a_turn_of_the_agent_fails_and_the_turn_goes_on() {
	let script = json!({ "prompt": [text("first"), json!({ "sleep": 500 }), text(" second"), done("turnEnded")] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client
		.prompt(&session.identifier, "Start")
		.await
		.expect("the first prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	let error = client.prompt(&session.identifier, "Again").await.expect_err("a turn runs");

	assert_eq!(error.code, error_code::TURN_RUNNING);
	assert!(error.message.contains("a turn is running"), "{}", error.message);

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(texts_of(&updates, "reply-0"), ["first second"]);
	assert_eq!(turns(&updates), [(TurnState::Idle, Some(StopReason::TurnEnded))]);
}

#[tokio::test]
async fn cancel_reaches_the_agent_and_ends_the_turn() {
	let fixture = Fixture::new(&json!({ "prompt": [text("working")], "cancel": [done("cancelled")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Work").await.expect("the prompt is sent");
	client.updates_until(|update| return sets_message(update, "reply-0")).await;

	let cancel = json!({ "session": session.identifier });
	client.call("session/cancel", &cancel).await.expect("the turn is cancelled");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(turns(&updates), [(TurnState::Idle, Some(StopReason::Cancelled))]);
}

#[tokio::test]
async fn cancel_without_a_turn_does_not_reach_the_agent() {
	let fixture = Fixture::new(&json!({ "cancel": [done("cancelled")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let cancel = json!({ "session": session.identifier });
	client.call("session/cancel", &cancel).await.expect("the call succeeds");

	client.prompt(&session.identifier, "Hi").await.expect("no turn runs");
}

#[tokio::test]
async fn a_permission_request_of_the_agent_stays_pending() {
	let fixture = Fixture::new(&json!({ "prompt": [print(&json!({ "type": "ask" }))] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Run it").await.expect("the prompt is sent");

	let waiting = |update: &Update| {
		return matches!(update, Update::SessionDetails(details) if details.waiting_for_person == Some(true));
	};

	let updates = client.updates_until(waiting).await;

	let request = updates.iter().find_map(|update| {
		return match update {
			Update::SessionPermissionRequest(request) => Some(request.status.clone()),
			_ => None,
		};
	});

	let details = fixture.sessions.open(&session.identifier).expect("the session exists");

	assert_eq!(request, Some(PermissionRequestStatus::Pending));
	assert_eq!(turns(&updates), [(TurnState::Running, None), (TurnState::WaitingForAnswer, None)]);
	assert!(details.waiting_for_person);
}
