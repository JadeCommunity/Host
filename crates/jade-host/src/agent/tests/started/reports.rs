//! How the report of a started session reaches the agent that started it.

use super::support::ToolHost;
use super::support::ends_turn_of;
use super::support::letters;
use super::support::working_script;
use crate::test_support::background_process;
use crate::test_support::wait_until_gone;
use jade_protocol::QueuePause;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::error_code;
use serde_json::json;

/// The reports in the transcript of a session: for each message, the texts that it
/// has.
fn reports_in(snapshot: &SessionSnapshot) -> Vec<Vec<String>> {
	return letters(snapshot)
		.into_iter()
		.filter(|(senders, _)| return senders.iter().any(|sender| return sender.purpose == SenderPurpose::Report))
		.map(|(_, texts)| return texts)
		.collect();
}

#[tokio::test]
async fn a_report_wakes_an_agent_that_rests() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	assert_eq!(host.details(&parent).state, SessionState::Active);

	host.finish(&started).await;

	let [report] = host.until_reported(1).await.try_into().expect("one report");

	assert!(
		report
			.starts_with(&format!("Report of the session \"Task\" ({started}), which you started. It finished after "))
	);
	assert!(report.ends_with("\n\n> the answer"), "{report}");
	assert_eq!(host.details(&parent).state, SessionState::Working, "the report started a turn");

	let snapshot = host.snapshot(&parent).await;
	let [(senders, texts)] = letters(&snapshot).try_into().expect("the report is in the transcript");

	assert_eq!((senders[0].session.clone(), senders[0].purpose.clone()), (started, SenderPurpose::Report));
	assert_eq!(texts, [report]);
	assert!(snapshot.queue.is_default(), "{:?}", snapshot.queue);
}

#[tokio::test]
async fn reports_that_come_in_a_turn_go_together_after_it_and_after_the_prompts_of_the_person() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.finish(&second).await;
	host.finish(&first).await;
	host.prompt(&parent, "One more thing").await;

	host.wait_until("both reports", |host| {
		return host.fixture.sessions.work().working == 1;
	})
	.await;

	let waiting = host.snapshot(&parent).await.queue;

	assert_eq!(waiting.reports, [first, second], "a client sees whose reports wait");
	assert_eq!((waiting.prompts.len(), waiting.paused), (1, None), "they take no place of a prompt");

	host.finish(&parent).await;
	host.wait_until("the prompt", |host| return host.read_by_agents().len() == 4)
		.await;

	assert_eq!(host.read_by_agents()[3], "One more thing", "the person goes first");
	assert_eq!(host.reports(), Vec::<String>::new());

	host.finish(&parent).await;
	host.until_reported(1).await;

	let snapshot = host.snapshot(&parent).await;
	let [texts] = reports_in(&snapshot).try_into().expect("one message has both");

	assert!(texts[0].contains("\"Second\"") && texts[1].contains("\"First\""), "in the order they ended: {texts:?}");
	assert!(snapshot.queue.is_default());
	assert_eq!(host.details(&parent).state, SessionState::Working);
}

#[tokio::test]
async fn every_turn_that_the_parent_asked_for_is_reported_once() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;
	host.message(&started, "And this").await;

	host.finish(&started).await;
	host.wait_until("the second turn", |host| return host.read_by_agents().len() == 3)
		.await;
	host.finish(&started).await;
	host.finish(&parent).await;
	host.until_reported(1).await;

	let snapshot = host.snapshot(&parent).await;

	assert_eq!(reports_in(&snapshot)[0].len(), 2, "both turns are in one message");

	host.finish(&parent).await;
	host.message(&started, "The last one").await;
	host.finish(&started).await;
	host.until_reported(2).await;

	let snapshot = host.snapshot(&parent).await;

	assert_eq!(reports_in(&snapshot).iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
}

#[tokio::test]
async fn a_turn_of_the_person_wakes_nobody_and_the_next_report_tells_of_it() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;
	host.finish(&parent).await;
	host.until_reported(1).await;
	host.finish(&parent).await;

	host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
		.await;
	host.prompt(&started, "What about this?").await;
	host.finish(&started).await;
	host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
		.await;

	assert_eq!(host.details(&parent).state, SessionState::Active, "the person knows how it ended");

	host.message(&started, "Go on").await;
	host.finish(&started).await;

	let reports = host.until_reported(2).await;

	assert!(!reports[0].contains("The person wrote to it too."), "{reports:?}");
	assert!(reports[1].contains(" The person wrote to it too.\n\n"), "{reports:?}");
}

#[tokio::test]
async fn a_person_who_stops_the_parent_is_not_disturbed_by_reports_until_they_go_on() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.call("session/cancel", &parent).await;
	host.wait_until("the rest", |host| return host.details(&parent).state == SessionState::Active)
		.await;

	assert_eq!(host.details(&first).state, SessionState::Working, "the others go on");
	assert!(host.details(&parent).queue_paused, "a report would wait");

	host.finish(&first).await;
	host.wait_until("the report", |host| return host.fixture.sessions.work().working == 1)
		.await;

	let queue = host.snapshot(&parent).await.queue;

	assert_eq!((queue.reports, queue.paused), (vec![first.clone()], Some(QueuePause::TurnNotFinished)));
	assert_eq!(host.details(&parent).state, SessionState::Active);

	host.call("queue/continue", &parent).await;
	host.until_reported(1).await;
	host.finish(&parent).await;
	host.finish(&second).await;

	let reports = host.until_reported(2).await;

	assert!(reports[0].contains("\"First\"") && reports[1].contains("\"Second\""), "{reports:?}");
}

#[tokio::test]
async fn a_new_prompt_of_the_person_ends_a_pause_that_holds_back_reports_alone() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.call("session/cancel", &parent).await;
	host.until(|update| return ends_turn_of(update, &parent)).await;
	host.finish(&started).await;
	host.wait_until("the report", |host| return host.fixture.sessions.work().is_idle())
		.await;

	host.prompt(&parent, "I meant that").await;

	assert!(!host.details(&parent).queue_paused);
	assert_eq!(host.reports(), Vec::<String>::new(), "the turn of the person goes first");

	host.finish(&parent).await;
	host.until_reported(1).await;
}

#[tokio::test]
async fn stopping_all_leaves_the_parent_in_peace_and_it_hears_of_it_later() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.call("session/cancel_started", &parent).await;
	host.wait_until("the end", |host| return host.fixture.sessions.work().is_idle())
		.await;

	assert_eq!(host.snapshot(&parent).await.queue.reports, [first, second]);
	assert_eq!(host.details(&parent).state, SessionState::Active);

	host.call("queue/continue", &parent).await;
	host.until_reported(1).await;

	let texts = reports_in(&host.snapshot(&parent).await).concat();

	assert_eq!(texts.len(), 2);
	assert!(
		texts
			.iter()
			.all(|text| return text.contains(". It was stopped by the person after ") && text.contains(" only when "))
	);
}

/// The parent stops a turn itself, and hears of it because it did not hear of the
/// turn before yet.
#[tokio::test]
async fn a_report_of_a_turn_that_the_parent_stopped_does_not_name_the_person() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.message(&started, "And this").await;
	host.finish(&started).await;
	host.wait_until("the second turn", |host| return host.read_by_agents().len() == 3)
		.await;

	host.tool(&parent, "stop", json!({ "session": started }))
		.await
		.expect("it stops");

	host.wait_until("the rest", |host| return host.details(&started).state == SessionState::Active)
		.await;

	host.finish(&parent).await;
	host.until_reported(1).await;

	let texts = reports_in(&host.snapshot(&parent).await).concat();

	assert_eq!(texts.len(), 2);
	assert!(texts[0].contains(". It finished after "), "{texts:?}");
	assert!(texts[1].contains(". It was stopped by you after "), "{texts:?}");
	assert!(!texts[1].contains("the person"), "{texts:?}");
}

/// The agent of the parent exited at rest, and a process that it left behind holds
/// its output, so its run has not ended when the report comes.
#[tokio::test]
async fn a_report_to_an_agent_that_just_exited_reaches_the_next_one() {
	let mut script = working_script();
	script["configure"] = json!([{ "processFile": "agent.process" }, { "holdOutput": 5000 }, { "exit": 1 }]);

	let mut host = ToolHost::new(&script).await;
	let parent = host.parent.clone();

	host.fixture.write_script(&working_script());

	let started = host.start("Task").await;
	host.until_ready(&started).await;

	let value = json!({ "type": "select", "value": "small" });

	host.client
		.call("session/set_config_option", &json!({ "session": parent, "option": "model", "value": value }))
		.await
		.expect("the agent exits");

	// It is gone once the host saw its end.
	wait_until_gone(background_process(&host.fixture.folder("first").join("agent.process"))).await;
	host.finish(&started).await;
	host.until_reported(1).await;

	assert!(host.snapshot(&parent).await.queue.is_default());
}

#[tokio::test]
async fn a_parent_that_settles_gets_every_report_first() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.call("session/settle", &parent).await;

	assert!(host.details(&parent).settles_after_turn);

	for (count, started) in [(1, &first), (2, &second)] {
		host.finish(started).await;
		host.until_reported(count).await;

		assert!(host.details(&parent).settles_after_turn, "the report wakes it, and it still settles");

		host.finish(&parent).await;
	}

	host.wait_until("the end", |host| {
		return [&parent, &first, &second]
			.into_iter()
			.all(|session| return host.details(session).state == SessionState::Settled);
	})
	.await;
}

#[tokio::test]
async fn nobody_reports_to_a_deleted_session_or_writes_to_it() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let first = host.start("First").await;
	let second = host.start("Second").await;

	host.call("session/delete", &parent).await;

	let refused = host
		.tool(&second, "message", json!({ "text": "Which one?" }))
		.await
		.expect_err("nobody reads it");

	assert_eq!(refused.code, error_code::CALLER_NOT_FOUND, "it is deleted with its parent");

	host.finish(&first).await;
	host.finish(&second).await;
	host.wait_until("the end", |host| return host.fixture.sessions.work().is_idle())
		.await;

	assert_eq!(host.details(&parent).state, SessionState::Settled);
	assert_eq!(host.reports(), Vec::<String>::new());
	assert!(host.snapshot(&parent).await.queue.is_default());
}

/// A message of the parent waited in a paused queue when both settled. The person
/// lets it go on, and nobody hears of it until the parent is back.
#[tokio::test]
async fn a_report_to_a_settled_session_wakes_it_when_the_person_brings_it_back() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	assert!(host.message(&started, "And this").await);
	host.call("session/cancel", &started).await;
	host.wait_until("the stop", |host| return host.details(&started).state == SessionState::Active)
		.await;

	host.finish(&parent).await;
	host.until_reported(1).await;
	host.finish(&parent).await;
	host.call("session/settle", &parent).await;

	assert_eq!(host.details(&parent).state, SessionState::Settled);

	host.call("queue/continue", &started).await;
	host.finish(&started).await;
	host.wait_until("the rest", |host| return host.fixture.sessions.work().is_idle())
		.await;

	assert_eq!(host.reports().len(), 1, "nobody reads what a settled session gets");

	host.call("session/bring_back", &parent).await;
	host.until_reported(2).await;
}

#[tokio::test]
async fn a_report_starts_the_agent_of_a_parent_that_has_none() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Task").await;

	host.call("session/close", &parent).await;
	assert!(!host.fixture.sessions.has_agent(&parent));

	host.finish(&started).await;
	host.until_reported(1).await;
}

#[tokio::test]
async fn an_agent_that_exits_is_reported_with_its_error() {
	let mut host = ToolHost::new(&working_script()).await;
	let mut script = working_script();
	script["prompt"] = json!([{ "standardError": "the model went away" }, { "exit": 3 }]);
	host.fixture.write_script(&script);

	host.start("Task").await;

	let [report] = host.until_reported(1).await.try_into().expect("one report");

	assert!(report.contains(". It ended, because its agent did after "), "{report}");
	assert!(report.contains(" The error: \"the agent ended with the exit code 3\"."), "{report}");
}

/// The host is about to stop just when a session ends, so nothing wakes its
/// parent. The next host still has the report.
#[tokio::test]
async fn a_report_is_no_work_of_the_host_and_a_started_session_is() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.call("session/cancel", &parent).await;
	host.until(|update| return ends_turn_of(update, &parent)).await;

	assert_eq!(host.fixture.sessions.work().working, 1);
	assert!(host.fixture.sessions.close_when_idle().is_err(), "the started session works");

	host.finish(&started).await;
	host.wait_until("the rest", |host| return host.fixture.sessions.work().is_idle())
		.await;

	assert_eq!(host.snapshot(&parent).await.queue.reports, [started]);
	assert_eq!(host.fixture.sessions.close_when_idle(), Ok(()));
}
