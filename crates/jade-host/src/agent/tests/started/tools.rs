//! What an agent does with the tools of `jade mcp`.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use jade_protocol::AgentToolListResult;
use jade_protocol::AgentToolReadResult;
use jade_protocol::HostSessions;
use jade_protocol::MessageRole;
use jade_protocol::MessageSender;
use jade_protocol::SenderPurpose;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::json;

/// Whether `update` says that `session` waits for the person.
fn waits(update: &Update, session: &SessionIdentifier) -> bool {
	return matches!(
		update,
		Update::SessionDetails(details) if details.session == *session && details.waiting_for_person == Some(true)
	);
}

#[tokio::test]
async fn an_agent_starts_a_session_with_a_parent_a_title_and_a_brief() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("  Whole\ncommand ").await;
	let Session { parent: found, title, project, agent, state, .. } = host.details(&started);

	assert_eq!(found, Some(parent.clone()));
	assert_eq!(title.as_deref(), Some("Whole command"), "the title is one line");
	assert_eq!(state, SessionState::Working);
	assert_eq!((project, agent), (host.details(&parent).project, host.details(&parent).agent));

	let snapshot = host.snapshot(&started).await;

	let [(senders, texts)] = letters(&snapshot).try_into().expect("the brief is the first message");

	assert_eq!(senders, [MessageSender::new(parent, SenderPurpose::Brief)]);
	assert!(texts[0].starts_with("The session \"Lead\" ("), "{}", texts[0]);
	assert!(texts[0].ends_with("\n\n> Do   Whole\n> command "), "{}", texts[0]);
}

#[tokio::test]
async fn a_started_session_keeps_the_title_of_its_parent_and_starts_on_its_model() {
	let mut script = working_script();
	script["start"] = json!([
		{ "keep": "started.jsonl" },
		print(&json!({ "type": "title", "title": "The agent's own" })),
		print(&json!({ "type": "options", "model": "large" })),
	]);

	let mut host = ToolHost::new(&script).await;
	let parent = host.parent.clone();

	let started = host.start("Task").await;

	host.until_ready(&started).await;

	assert_eq!(host.details(&parent).title.as_deref(), Some("The agent's own"));
	assert_eq!(host.details(&started).title.as_deref(), Some("Task"));

	let starts = std::fs::read_to_string(host.fixture.folder("first").join("started.jsonl")).expect("the starts read");
	let last: serde_json::Value = serde_json::from_str(starts.lines().last().expect("a start")).expect("JSON");

	assert_eq!(last["model"]["model"], "large", "the model that the parent has now");
}

#[tokio::test]
async fn a_started_session_writes_to_its_parent_and_to_no_other_above_or_beside_it() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	let beside = host.start("Beside").await;

	let to_the_one_beside = host
		.tool(&started, "message", json!({ "session": beside, "text": "Hi" }))
		.await
		.expect_err("the parent started it");

	let to_itself = host
		.tool(&started, "message", json!({ "session": started, "text": "Hi" }))
		.await
		.expect_err("it started no session");

	let introduced = host
		.tool(&started, "introduce", json!({}))
		.await
		.expect("the host knows the caller");
	let asked = host
		.tool(&started, "message", json!({ "text": "Which one?" }))
		.await
		.expect("the parent gets it");

	assert_eq!(to_the_one_beside.code, error_code::SESSION_NOT_STARTED_BY_CALLER);
	assert_eq!(to_itself.code, error_code::SESSION_NOT_STARTED_BY_CALLER);
	assert_eq!(introduced, json!({ "session": started, "parent": parent }));
	assert_eq!(asked, json!({ "queued": true }), "the parent has a turn");

	host.finish(&parent).await;
	host.wait_until("the message", |host| return host.read_by_agents().len() == 4)
		.await;

	// The agent of the started session can read its brief later than the parent reads this.
	let question = host
		.read_by_agents()
		.into_iter()
		.find(|text| return text.ends_with("Which one?"))
		.expect("the parent read it");

	assert!(question.starts_with("A message from the session \"Task\" ("), "{question}");
	assert!(question.ends_with("), which you started.\n\n> Which one?"), "{question}");
}

#[tokio::test]
async fn a_message_reaches_a_session_that_rests_at_once_and_one_that_works_after_its_turn() {
	let mut host = ToolHost::new(&working_script()).await;
	let started = host.start("Task").await;

	assert!(host.message(&started, "And this").await, "it works on its brief");

	host.finish(&started).await;
	host.wait_until("the second turn", |host| return host.read_by_agents().len() >= 2)
		.await;
	host.finish(&started).await;

	let parent = host.parent.clone();
	host.until_reported(1).await;
	host.finish(&parent).await;
	host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
		.await;

	assert!(!host.message(&started, "One more").await, "it rests");
	host.wait_until("the third turn", |host| {
		return host
			.read_by_agents()
			.iter()
			.any(|text| return text.ends_with("which started you.\n\n> One more"));
	})
	.await;
}

#[tokio::test]
async fn no_more_sessions_work_than_the_host_lets_and_one_that_waits_for_the_person_does_not_count() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.fixture.set_started_at_once(2);

	let first = host.start("First").await;
	let second = host.start("Second").await;

	// Its agent has read its script, before the test writes another.
	host.until_ready(&second).await;

	let refused = host
		.tool(&parent, "start", json!({ "title": "Third", "brief": "Do it" }))
		.await
		.expect_err("two work");

	assert_eq!(refused.code, error_code::STARTED_LIMIT_REACHED);
	assert!(refused.message.starts_with("2 started sessions work already"), "{}", refused.message);
	assert_eq!(host.fixture.sessions.list().sessions.len(), 3, "no session was made");

	host.finish(&first).await;

	// The next session asks the person in its turn, so another one can work beside it.
	host.fixture
		.write_script(&json!({ "prompt": [print(&json!({ "type": "ask" }))], "answer": [done("turnEnded")] }));

	let asking = host.start("Third").await;
	host.until(|update| return waits(update, &asking)).await;

	host.fixture.write_script(&working_script());
	host.start("Fourth").await;

	// The one that rests needs a place for its next turn too.
	let refused = host
		.tool(&parent, "message", json!({ "session": first, "text": "Go on" }))
		.await;

	assert!(refused.is_err_and(|error| return error.code == error_code::STARTED_LIMIT_REACHED));
	assert!(host.message(&second, "Go on").await, "a message to one that works waits, and needs no place");
}

#[tokio::test]
async fn sessions_that_start_at_once_do_not_pass_the_limit() {
	const ATTEMPTS: usize = 8;

	let host = ToolHost::new(&working_script()).await;
	host.fixture.set_started_at_once(3);

	let secret = host.fixture.sessions.secret(&host.parent).expect("the agent runs");
	let mut starts = tokio::task::JoinSet::new();

	for attempt in 0..ATTEMPTS {
		let sessions = host.fixture.sessions.clone();

		let parameters = jade_protocol::AgentToolStartParameters {
			secret: secret.clone(),
			title: attempt.to_string(),
			brief: "Do it".to_owned(),
			model: None,
			effort: None,
		};

		starts.spawn(async move { return sessions.start_session(parameters).await });
	}

	let started = starts.join_all().await.iter().filter(|start| return start.is_ok()).count();

	assert_eq!(started, 3);
	assert_eq!(host.fixture.sessions.work(), HostSessions { working: 3, ..HostSessions::default() });
}

#[tokio::test]
async fn the_parent_lists_reads_and_stops_what_it_started() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.finish(&first).await;
	host.message(&second, "And this").await;

	let list = host.tool(&parent, "list", json!({})).await.expect("the list");
	let list: AgentToolListResult = serde_json::from_value(list).expect("the list decodes");
	let [rests, works] = list.sessions.as_slice() else {
		panic!("two sessions: {list:?}");
	};

	assert_eq!((rests.title.as_str(), &rests.state), ("First", &SessionState::Active));
	assert_eq!(rests.stop_reason, Some(StopReason::TurnEnded));
	assert_eq!((works.title.as_str(), &works.state, works.queued), ("Second", &SessionState::Working, 1));
	assert!(rests.since.is_some() && works.since.is_some());

	let read = host
		.tool(&parent, "read", json!({ "session": first, "messages": 1 }))
		.await
		.expect("the messages");
	let read: AgentToolReadResult = serde_json::from_value(read).expect("the messages decode");

	assert_eq!(read.messages.len(), 1);
	assert_eq!((&read.messages[0].role, read.messages[0].text.as_str()), (&MessageRole::Assistant, "the answer"));

	let stopped = host
		.tool(&parent, "stop", json!({ "session": second }))
		.await
		.expect("it stops");
	let rested = host
		.tool(&parent, "stop", json!({ "session": first }))
		.await
		.expect("nothing to stop");
	let unknown = host
		.tool(&parent, "stop", json!({ "session": parent }))
		.await
		.expect_err("not started");

	assert_eq!((stopped, rested), (json!({ "stopped": true }), json!({ "stopped": false })));
	assert_eq!(unknown.code, error_code::SESSION_NOT_STARTED_BY_CALLER);

	host.wait_until("the stop", |host| return host.details(&second).state == SessionState::Active)
		.await;
	host.finish(&parent).await;

	let reports = host.until_reported(1).await;

	assert!(reports[0].contains("\"First\""), "{reports:?}");
	assert!(!reports[0].contains("\"Second\""), "the parent stopped it itself: {reports:?}");
}
