//! Sessions that start others, which start others again.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::AgentToolListResult;
use jade_protocol::QueuePause;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::error_code;
use rusqlite::Connection;
use serde_json::json;

const SETTLED: (SessionState, bool) = (SessionState::Settled, false);

/// The person's session, one that it started, and one that this started. All of
/// them have a turn.
async fn three_levels() -> (ToolHost, SessionIdentifier, SessionIdentifier, SessionIdentifier) {
	let mut host = ToolHost::new(&working_script()).await;
	let top = host.parent.clone();

	host.prompt(&top, "Lead").await;

	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;

	let bottom = host.start_under(&middle, "Bottom").await;
	host.until_ready(&bottom).await;

	return (host, top, middle, bottom);
}

#[tokio::test]
async fn a_started_session_starts_others_at_any_depth() {
	const LEVELS: usize = 6;

	let mut host = ToolHost::new(&working_script()).await;
	let mut parent = host.parent.clone();

	for level in 0..LEVELS {
		let started = host.start_under(&parent, &format!("Level {level}")).await;

		host.until_ready(&started).await;

		assert_eq!(host.details(&started).parent, Some(parent), "it names the one that started it");
		parent = started;
	}

	let nephew = host
		.tool(&host.parent.clone(), "message", json!({ "session": parent, "text": "Hi" }))
		.await
		.expect_err("only its own parent writes to it");

	assert_eq!(nephew.code, error_code::SESSION_NOT_STARTED_BY_CALLER);
	assert_eq!(host.fixture.sessions.work().working, 6);
}

#[tokio::test]
async fn a_session_that_waits_for_others_reports_once_at_the_end() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&top).await;
	host.until_rest(&top).await;
	host.finish(&middle).await;
	host.until_rest(&middle).await;

	let list = host.tool(&top, "list", json!({})).await.expect("the list");
	let list: AgentToolListResult = serde_json::from_value(list).expect("the list decodes");

	assert_eq!((list.sessions[0].waits_for_sessions, &list.sessions[0].state), (1, &SessionState::Active));
	assert_eq!(host.snapshot(&top).await.queue.reports, [], "a turn that ends to wait is no result");

	host.finish(&bottom).await;
	host.until_report_of("Bottom").await;

	assert_eq!(host.reports_of("Middle"), Vec::<String>::new(), "it works on what it heard");

	host.finish(&middle).await;

	let report = host.until_report_of("Middle").await;

	assert!(report.contains(". It finished after "), "{report}");

	let messages = letters(&host.snapshot(&top).await);
	let [(senders, _)] = messages.as_slice() else {
		panic!("the top was woken once for all of it: {messages:?}");
	};

	let snapshot = host.snapshot(&middle).await;
	let [asked, woken] = snapshot.turn_times.as_slice() else {
		panic!("two turns: {:?}", snapshot.turn_times);
	};

	let turn = senders[0].turn.as_ref().expect("the facts of the report");

	assert_eq!((turn.started_at, turn.ended_at), (asked.started_at, woken.ended_at), "it is about both turns");
	assert_eq!(turn.stop_reason, Some(StopReason::TurnEnded));

	host.finish(&top).await;
	host.until_rest(&top).await;

	assert!(host.fixture.sessions.work().is_idle());
	assert_eq!(host.reports().len(), 2);
}

/// The middle session answers a question of the top one while another works under
/// it. Its last message is no answer, and the host says so with the question.
#[tokio::test]
async fn a_message_to_a_session_that_waits_says_how_to_answer_now() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&middle).await;
	host.until_rest(&middle).await;

	assert!(!host.message(&middle, "How far are you?").await);

	host.wait_until("the question", |host| return host.read_by_agents().len() == 4)
		.await;

	let question = host.read_by_agents().pop().expect("the question");

	assert!(question.contains(" Answer with the tool `message` when "), "{question}");

	host.tool(&middle, "message", json!({ "text": "Half" }))
		.await
		.expect("the top gets it");
	host.finish(&middle).await;
	host.finish(&bottom).await;
	host.until_report_of("Bottom").await;

	assert_eq!(host.snapshot(&top).await.queue.reports, []);
}

#[tokio::test]
async fn a_session_that_the_person_stops_while_others_work_is_reported_at_once() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&top).await;
	host.call("session/cancel", &middle).await;

	let report = host.until_report_of("Middle").await;

	assert!(report.contains(". It was stopped by the person after "), "{report}");
	assert_eq!(host.details(&bottom).state, SessionState::Working, "the others go on");

	host.finish(&bottom).await;
	host.until_rest(&bottom).await;

	let queue = host.snapshot(&middle).await.queue;

	assert_eq!((queue.reports, queue.paused), (vec![bottom], Some(QueuePause::TurnNotFinished)));
}

#[tokio::test]
async fn stopping_all_reaches_every_level_and_wakes_nobody() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&top).await;
	host.finish(&middle).await;
	host.until_rest(&middle).await;
	host.call("session/cancel_started", &top).await;
	host.wait_until("the end", |host| return host.fixture.sessions.work().is_idle())
		.await;

	for (session, waits_for) in [(&middle, &bottom), (&top, &middle)] {
		let queue = host.snapshot(session).await.queue;

		assert_eq!((queue.reports, queue.paused), (vec![waits_for.clone()], Some(QueuePause::TurnNotFinished)));
	}

	assert_eq!(host.reports(), Vec::<String>::new());

	host.call("queue/continue", &top).await;

	let report = host.until_report_of("Middle").await;

	assert!(report.contains(" The person stopped the sessions that it started, so it waits."), "{report}");

	// The top session lets the middle one go on, which then hears of the bottom one.
	assert!(!host.message(&middle, "Go on").await);

	host.finish(&middle).await;
	host.until_report_of("Bottom").await;
}

#[tokio::test]
async fn a_session_settles_after_all_under_it_and_after_every_report() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&middle).await;
	host.finish(&top).await;
	host.until_rest(&top).await;
	host.call("session/settle", &top).await;

	assert_eq!(host.state(&top), (SessionState::Active, true), "one works two levels under it");

	host.finish(&bottom).await;
	host.until_report_of("Bottom").await;

	assert_eq!(host.state(&top), (SessionState::Active, true), "the middle one has a turn again");

	host.finish(&middle).await;
	host.until_report_of("Middle").await;
	host.finish(&top).await;

	host.wait_until("the end", |host| {
		return [&top, &middle, &bottom]
			.into_iter()
			.all(|session| return host.state(session) == SETTLED && !host.fixture.sessions.has_agent(session));
	})
	.await;
}

#[tokio::test]
async fn deleting_a_session_ends_all_under_it_without_another_turn() {
	let (mut host, top, middle, bottom) = three_levels().await;

	assert!(
		host.tool(&middle, "message", json!({ "session": bottom, "text": "More" }))
			.await
			.is_ok()
	);

	host.finish(&middle).await;
	host.until_rest(&middle).await;
	host.call("session/delete", &top).await;

	assert_eq!(host.state(&middle), SETTLED, "it only waited");
	assert_eq!(host.state(&bottom), (SessionState::Working, true));
	assert!(host.snapshot(&bottom).await.queue.is_default(), "the message of a deleted session goes");

	host.finish(&bottom).await;
	host.finish(&top).await;
	host.wait_until("the end", |host| {
		return [&top, &middle, &bottom]
			.into_iter()
			.all(|session| return host.state(session) == SETTLED);
	})
	.await;

	assert_eq!(host.reports(), Vec::<String>::new());
}

/// The person deletes the middle session, so nothing more comes from it, and the
/// top one goes on with that.
#[tokio::test]
async fn a_session_whose_started_one_the_person_deletes_hears_of_it() {
	let (mut host, top, middle, _) = three_levels().await;

	host.finish(&top).await;
	host.finish(&middle).await;
	host.until_rest(&middle).await;
	host.call("session/delete", &middle).await;
	host.until_report_of("Middle").await;
}

#[tokio::test]
async fn a_crash_at_three_levels_loses_no_report_and_repeats_none() {
	let (mut host, top, middle, bottom) = three_levels().await;

	host.finish(&middle).await;
	host.until_rest(&middle).await;

	assert_eq!(host.crash().await, 0);
	assert_eq!(host.waiting().await, (vec![middle.clone()], Some(QueuePause::HostStopped)));

	host.call("queue/continue", &top).await;

	let report = host.until_report_of("Middle").await;

	assert!(report.contains(" Sessions that it started have not reported to it."), "{report}");
	assert!(!host.message(&middle, "Go on").await, "a message of the parent ends the pause");

	host.client.subscribe(&middle).await;
	host.finish(&middle).await;

	let interrupted = host.until_report_of("Bottom").await;

	assert!(interrupted.contains(". It was interrupted, because the host stopped."), "{interrupted}");

	host.finish(&middle).await;
	host.client.subscribe(&top).await;
	host.finish(&top).await;
	host.wait_until("the last report", |host| return host.reports_of("Middle").len() == 2)
		.await;

	assert_eq!(host.reports_of("Bottom").len(), 1);
	assert!(!host.details(&bottom).queue_paused);
}

#[tokio::test]
async fn a_session_that_waits_for_others_takes_no_place_of_one_that_works() {
	let mut host = ToolHost::new(&working_script()).await;
	let top = host.parent.clone();

	host.fixture.set_started_at_once(2);

	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;
	host.start_under(&middle, "Bottom").await;

	let brief = json!({ "title": "Another", "brief": "Do it" });
	let refused = host.tool(&top, "start", brief.clone()).await.expect_err("two work");

	assert_eq!(refused.code, error_code::STARTED_LIMIT_REACHED);

	host.finish(&middle).await;
	host.until_rest(&middle).await;
	host.tool(&top, "start", brief).await.expect("one works and one waits");
}

/// The database has as many sessions that did not finish as the host lets, without
/// an agent for each of them.
#[tokio::test]
async fn a_tree_that_grows_without_an_end_stops() {
	let mut host = ToolHost::new(&working_script()).await;
	let started = host.start("Task").await;

	host.finish(&started).await;
	host.until_reported(1).await;

	let database = Connection::open(host.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
		.expect("the database opens");

	database
		.execute_batch(&format!(
			"CREATE TEMP TABLE copies AS SELECT * FROM sessions WHERE identifier = '{started}';
			WITH RECURSIVE numbers (number) AS (SELECT 1 UNION ALL SELECT number + 1 FROM numbers WHERE number < 100)
			INSERT INTO sessions SELECT 'copy-' || number AS identifier, {} FROM copies, numbers;
			INSERT INTO assignments (session, first_turn, last_turn, resumed, stage)
			SELECT identifier, 'asked', 'asked', FALSE, 'open' FROM sessions WHERE identifier LIKE 'copy-%';",
			columns_after_the_first(&database)
		))
		.expect("the sessions are written");

	drop(database);
	host.crash().await;

	let top = host.parent.clone();

	host.prompt(&top, "Go on").await;

	let refused = host
		.tool(&top, "start", json!({ "title": "Another", "brief": "Do it" }))
		.await
		.expect_err("too many have not finished");

	assert_eq!(refused.code, error_code::UNFINISHED_LIMIT_REACHED);
}

fn columns_after_the_first(database: &Connection) -> String {
	return database
		.prepare("SELECT name FROM pragma_table_info('sessions') WHERE cid > 0 ORDER BY cid")
		.expect("the columns")
		.query_map([], |row| return row.get::<_, String>(0))
		.expect("the names")
		.collect::<Result<Vec<_>, _>>()
		.expect("the names read")
		.join(", ");
}
