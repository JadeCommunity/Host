//! Who stops a session with others under it, and who hears how it goes on.

use super::support::ToolHost;
use super::support::letters;
use super::support::working_script;
use crate::agent::SessionOptions;
use crate::agent::tests::support::Fixture;
use jade_protocol::QueuePause;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::time::Duration;

/// The person's session, one that it started, and one that this started. All of
/// them have a turn.
async fn levels_of(fixture: Fixture) -> (ToolHost, SessionIdentifier, SessionIdentifier, SessionIdentifier) {
	let mut host = ToolHost::of(fixture).await;
	let top = host.parent.clone();

	host.prompt(&top, "Lead").await;

	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;

	let bottom = host.start_under(&middle, "Bottom").await;
	host.until_ready(&bottom).await;

	return (host, top, middle, bottom);
}

async fn levels(script: &Value) -> (ToolHost, SessionIdentifier, SessionIdentifier, SessionIdentifier) {
	return levels_of(Fixture::new(script)).await;
}

/// Finishes the turn of `session`, which then rests.
async fn finish(host: &mut ToolHost, session: &SessionIdentifier) {
	host.finish(session).await;
	host.until_rest(session).await;
}

/// The person corrects a session that they stopped, after its parent heard of the
/// stop. The parent asked for that work, so it hears the result, and nothing of what
/// the person talks about after it.
#[tokio::test]
async fn the_parent_hears_how_a_session_ends_that_the_person_stopped_and_corrected() {
	let mut host = ToolHost::new(&working_script()).await;
	let top = host.parent.clone();
	let middle = host.start("Middle").await;

	host.until_ready(&middle).await;
	host.call("session/cancel", &middle).await;

	let stopped = host.until_reports_of("Middle", 1).await.remove(0);

	assert!(stopped.contains(". It was stopped by the person after "), "{stopped}");

	finish(&mut host, &top).await;
	host.prompt(&middle, "Do it in another way").await;
	finish(&mut host, &middle).await;

	let result = host.until_reports_of("Middle", 2).await.remove(1);

	assert!(result.contains(". It finished after "), "{result}");
	assert!(result.contains(" and the person went on with it after that. It finished"), "{result}");

	finish(&mut host, &top).await;
	host.prompt(&middle, "And what is the time?").await;
	finish(&mut host, &middle).await;

	assert_eq!(host.snapshot(&top).await.queue.reports, [], "that was not asked for");
	assert_eq!(host.reports_of("Middle").len(), 2);
}

/// The parent did not hear of the stop yet, so it hears of all of it once.
#[tokio::test]
async fn a_correction_before_the_parent_heard_of_the_stop_is_one_report() {
	let mut host = ToolHost::new(&working_script()).await;
	let top = host.parent.clone();

	host.prompt(&top, "Lead").await;

	let middle = host.start("Middle").await;

	host.until_ready(&middle).await;
	host.call("session/cancel", &middle).await;
	host.until_rest(&middle).await;
	host.prompt(&middle, "Do it in another way").await;

	assert_eq!(host.snapshot(&top).await.queue.reports, [], "it goes on");

	finish(&mut host, &middle).await;
	host.finish(&top).await;

	let result = host.until_report_of("Middle").await;

	assert!(result.contains(". It finished after "), "{result}");
}

/// The parent asks for more while the session waits for another one. What it said
/// when it began to wait is no result, so one report has all of it.
#[tokio::test]
async fn two_turns_of_which_the_first_only_waited_are_one_report() {
	let (mut host, top, middle, bottom) = levels(&working_script()).await;

	finish(&mut host, &middle).await;

	assert!(!host.message(&middle, "And this").await);

	finish(&mut host, &middle).await;
	host.finish(&bottom).await;
	host.until_report_of("Bottom").await;
	finish(&mut host, &middle).await;
	host.finish(&top).await;
	host.until_report_of("Middle").await;

	let senders: Vec<_> = letters(&host.snapshot(&top).await)
		.into_iter()
		.flat_map(|(senders, _)| return senders)
		.filter(|sender| return sender.purpose == SenderPurpose::Report)
		.collect();

	assert_eq!(senders.len(), 1, "{senders:?}");
}

#[tokio::test]
async fn an_agent_that_stops_a_session_stops_all_under_it() {
	let (mut host, top, middle, bottom) = levels(&working_script()).await;

	finish(&mut host, &middle).await;

	let stopped = host
		.tool(&top, "stop", json!({ "session": middle }))
		.await
		.expect("the session waits for one that works");

	assert_eq!(stopped, json!({ "stopped": true }));
	host.until_rest(&bottom).await;

	let queue = host.snapshot(&middle).await.queue;

	assert_eq!((queue.reports, queue.paused), (vec![bottom], Some(QueuePause::TurnNotFinished)));

	finish(&mut host, &top).await;

	assert_eq!(host.reports(), Vec::<String>::new(), "it knows that it stopped them");

	// It goes on with a message, and the session hears why the one under it did not finish.
	host.message(&middle, "Go on with less").await;
	host.finish(&middle).await;

	let report = host.until_report_of("Bottom").await;

	assert!(report.contains(". It was stopped by a session above you after "), "{report}");
	assert!(!report.contains("the person"), "{report}");

	host.finish(&middle).await;
	host.until_report_of("Middle").await;

	let nothing = host.tool(&top, "stop", json!({ "session": middle })).await;

	assert_eq!(nothing, Ok(json!({ "stopped": false })));
}

/// The agent does not end its turn when it is cancelled, and goes on with its calls.
#[tokio::test]
async fn an_agent_whose_turn_was_stopped_gives_no_more_work_to_others() {
	let mut script = working_script();
	script.as_object_mut().expect("an object").remove("cancel");

	let (mut host, top, middle, bottom) = levels(&script).await;

	host.call("session/cancel_started", &top).await;

	assert_eq!(host.details(&middle).state, SessionState::Working, "its turn has not ended");

	let calls = [
		("start", json!({ "title": "Another", "brief": "Do it" })),
		("message", json!({ "session": bottom, "text": "More" })),
		("message", json!({ "text": "And now?" })),
	];

	for (tool, parameters) in calls {
		let refused = host.tool(&middle, tool, parameters).await.expect_err("the person stopped it");

		assert_eq!(refused.code, error_code::TURN_STOPPED, "{tool}");
	}

	host.start("Another").await;
}

/// The middle session gave its process back while it waited. Its agent cannot start
/// for the report, and nobody stopped anything.
#[tokio::test]
async fn a_report_of_a_session_whose_agent_did_not_start_says_why() {
	let options = SessionOptions { rest_limit: Duration::from_millis(300), ..SessionOptions::default() };
	let (mut host, top, middle, bottom) = levels_of(Fixture::with_options(&working_script(), options)).await;

	host.finish(&middle).await;
	host.wait_until("the end", |host| return !host.fixture.sessions.has_agent(&middle))
		.await;

	let folder = host.fixture.folder("first");
	let gone = folder.with_file_name("gone");

	fs::rename(&folder, &gone).expect("the folder goes");
	host.finish(&bottom).await;
	host.wait_until("the error", |host| return host.details(&middle).error.is_some())
		.await;
	fs::rename(&gone, &folder).expect("the folder comes back");
	host.finish(&top).await;

	let report = host.until_report_of("Middle").await;

	assert!(!report.contains("The person stopped"), "{report}");
	assert!(report.contains(" a message from you lets it go on. The error: \"the reports of other"), "{report}");
}

/// The one place that the host has is that of the session which gives the work, and
/// which then waits.
#[tokio::test]
async fn a_started_session_can_give_its_own_place_away() {
	let (mut host, top, middle, bottom) = levels(&working_script()).await;

	host.fixture.set_started_at_once(1);
	finish(&mut host, &bottom).await;

	let refused = host
		.tool(&top, "start", json!({ "title": "Other", "brief": "Do it" }))
		.await
		.expect_err("the session of a person has no place to give");

	assert_eq!(refused.code, error_code::STARTED_LIMIT_REACHED);

	host.tool(&middle, "message", json!({ "session": bottom, "text": "That one" }))
		.await
		.expect("the answer reaches it");

	let refused = host
		.tool(&middle, "start", json!({ "title": "Other", "brief": "Do it" }))
		.await
		.expect_err("it gave its place away already");

	assert_eq!(refused.code, error_code::STARTED_LIMIT_REACHED);
}
