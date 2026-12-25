//! The host stamps when each turn starts and ends, and keeps the times in the
//! session store (T-0060).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::script::sets_message;
use super::script::text;
use super::support::Client;
use super::support::Fixture;
use crate::agent::identifier::now;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionSnapshot;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use jade_protocol::Update;
use serde_json::json;

/// The times that each update of the turn in `updates` carries, in order.
fn times_of(updates: &[Update]) -> Vec<Option<TurnTimes>> {
	return updates
		.iter()
		.filter_map(|update| {
			return match update {
				Update::SessionTurn(turn) => Some(turn.times.clone()),
				_ => None,
			};
		})
		.collect();
}

/// The snapshot that a client which connects now gets of the session.
async fn snapshot(fixture: &Fixture, session: &SessionIdentifier) -> SessionSnapshot {
	let mut client = fixture.client().await;

	client.subscribe_from(&format!("session/{session}"), None).await;

	let Update::SessionSnapshot(snapshot) = client.next_update().await else {
		panic!("a subscription without a sequence number starts with a snapshot");
	};

	return *snapshot;
}

/// Sends a prompt, and returns the identifier of its message.
async fn prompt(client: &mut Client, session: &SessionIdentifier, text: &str) -> SessionPromptResult {
	let result = client.prompt(session, text).await.expect("the prompt is sent");

	return serde_json::from_value(result).expect("the result decodes");
}

#[tokio::test]
async fn a_turn_loaded_after_a_restart_keeps_its_times() {
	let script = json!({ "prompt": [text("Working"), json!({ "sleep": 300 }), done("turnEnded")] });
	let mut fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let before = now();
	let result = prompt(&mut client, &session.identifier, "Work").await;
	let updates = client.updates_until(ends_turn).await;
	let after = now();

	let live = times_of(&updates)
		.pop()
		.flatten()
		.expect("the end of the turn carries its times");

	drop(client);

	fixture.restart().await;

	let snapshot = snapshot(&fixture, &session.identifier).await;

	let [times] = snapshot.turn_times.as_slice() else {
		panic!("one turn ran: {:?}", snapshot.turn_times);
	};

	let ended_at = times.ended_at.expect("the turn ended");

	assert_eq!(times.prompt, result.message);
	assert!(before <= times.started_at && times.started_at <= ended_at && ended_at <= after, "{times:?}");
	assert!(ended_at.0 - times.started_at.0 >= 300, "the agent worked for 300 ms: {times:?}");
	assert_eq!(*times, live, "the snapshot has the times that the clients saw");
}

#[tokio::test]
async fn a_turn_that_waits_for_an_answer_keeps_its_start() {
	let script = json!({
		"prompt": [print(&json!({ "type": "ask" }))],
		"answer": [done("turnEnded")],
	});

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let result = prompt(&mut client, &session.identifier, "Run it").await;

	let mut updates = client
		.updates_until(|update| {
			return matches!(
				update,
				Update::SessionPermissionRequest(request) if request.status == PermissionRequestStatus::Pending
			);
		})
		.await;

	let answer = json!({ "session": session.identifier, "request": "request", "option": "allow" });
	client.call("permission/answer", &answer).await.expect("the answer is taken");

	updates.extend(client.updates_until(ends_turn).await);

	let snapshot = snapshot(&fixture, &session.identifier).await;

	let times: Vec<TurnTimes> = times_of(&updates)
		.into_iter()
		.map(|times| return times.expect("every update of the turn carries its times"))
		.collect();

	let started: Vec<_> = times.iter().map(|times| return (&times.prompt, times.started_at)).collect();
	let ended: Vec<bool> = times.iter().map(|times| return times.ended_at.is_some()).collect();

	assert_eq!(ended, [false, false, false, true], "running, waiting, running again, idle");
	assert_eq!(started, vec![(&result.message, times[0].started_at); 4]);
	assert_eq!(snapshot.turn_times, times[3..]);
}

#[tokio::test]
async fn two_turns_keep_their_own_times_in_order() {
	let fixture = Fixture::new(&json!({ "prompt": [text("Hi"), done("turnEnded")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let first = prompt(&mut client, &session.identifier, "One").await;
	client.updates_until(ends_turn).await;

	let second = prompt(&mut client, &session.identifier, "Two").await;
	client.updates_until(ends_turn).await;

	let snapshot = snapshot(&fixture, &session.identifier).await;
	let [one, two] = snapshot.turn_times.as_slice() else {
		panic!("two turns ran: {:?}", snapshot.turn_times);
	};

	let one_ended = one.ended_at.expect("the first turn ended");
	let two_ended = two.ended_at.expect("the second turn ended");

	assert_eq!((&one.prompt, &two.prompt), (&first.message, &second.message));
	assert!(
		one.started_at <= one_ended && one_ended <= two.started_at && two.started_at <= two_ended,
		"{one:?} {two:?}"
	);
}

#[tokio::test]
async fn a_second_end_of_the_driver_keeps_the_first_reason_and_end_time() {
	// The text after the second end names the reply of the third turn, because
	// the plugin counts each end.
	let script = json!({
		"prompt": [done("turnEnded"), json!({ "sleep": 50 }), done("cancelled"), text("after")],
	});

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	prompt(&mut client, &session.identifier, "Work").await;

	let updates = client.updates_until(|update| return sets_message(update, "reply-2")).await;
	let snapshot = snapshot(&fixture, &session.identifier).await;

	let [_, end] = times_of(&updates).try_into().expect("the turn starts and ends once");

	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::TurnEnded), "the first stop reason stays");
	assert_eq!(snapshot.turn_times, Vec::from_iter(end));
}

#[tokio::test]
async fn a_turn_cut_by_a_crash_keeps_its_start_and_has_no_end() {
	let mut fixture = Fixture::new(&json!({ "prompt": [text("working")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	let result = prompt(&mut client, &session.identifier, "Work").await;
	let updates = client.updates_until(|update| return sets_message(update, "reply-0")).await;

	let started = times_of(&updates)
		.pop()
		.flatten()
		.expect("the start of the turn carries its times");

	drop(client);

	let crashed = fixture.crash_and_restart().await;
	let snapshot = snapshot(&fixture, &session.identifier).await;

	drop(crashed);

	assert_eq!(snapshot.turn.state, TurnState::Idle);
	assert_eq!(snapshot.turn.stop_reason, Some(StopReason::HostStopped));
	assert_eq!(started.prompt, result.message);
	assert_eq!(started.ended_at, None);

	let interrupted = TurnTimes { stop_reason: Some(StopReason::HostStopped), ..started };

	assert_eq!(snapshot.turn_times, [interrupted], "the host does not know when it stopped");
}
