//! The topic `started/<identifier>`, which shows what the sessions under one do.

use super::support::ToolHost;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::script::text;
use crate::agent::tests::support::Client;
use jade_protocol::Cost;
use jade_protocol::QueuePause;
use jade_protocol::SessionIdentifier;
use jade_protocol::StartedEntry;
use jade_protocol::StartedSnapshot;
use jade_protocol::StopReason;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;

fn cost(amount: f64) -> Cost {
	return Cost { amount, currency: "USD".to_owned() };
}

fn usage(amount: f64) -> Value {
	let usage = json!({ "cost": { "amount": amount, "currency": "USD" } });

	return print(&json!({ "type": "update", "update": { "kind": "session/usage", "usage": usage } }));
}

fn tool_call(title: &str) -> Value {
	let update = json!({ "kind": "session/toolCall", "toolCall": title, "title": title, "status": "running" });

	return print(&json!({ "type": "update", "update": update }));
}

/// An agent that takes `steps` for a prompt and works until the test calls
/// [`ToolHost::finish`].
fn script(steps: &[Value]) -> Value {
	return json!({
		"start": [
			print(&json!({ "type": "session", "identifier": "agent-1" })),
			print(&json!({ "type": "options", "model": "small" })),
		],
		"prompt": steps,
		"configure": [text("the answer"), done("turnEnded")],
		"answer": [done("turnEnded")],
		"cancel": [done("cancelled")],
	});
}

/// A client of the topic of `session`, and what it starts with.
async fn follow(host: &ToolHost, session: &SessionIdentifier) -> (Client, StartedSnapshot) {
	let mut client = host.fixture.client().await;

	client.subscribe_from(&format!("started/{session}"), None).await;

	let Update::StartedSnapshot(snapshot) = client.next_update().await else {
		panic!("a new client starts with a snapshot");
	};

	return (client, snapshot);
}

/// The next entry of the topic for which `holds` does.
async fn entry(client: &mut Client, holds: impl Fn(&StartedEntry) -> bool + Send + Sync) -> StartedEntry {
	let updates = client
		.updates_until(|update| return matches!(update, Update::StartedSession(entry) if holds(entry)))
		.await;

	let Some(Update::StartedSession(entry)) = updates.into_iter().last() else {
		panic!("an entry");
	};

	return entry;
}

#[tokio::test]
async fn a_client_follows_what_the_started_sessions_do_and_what_they_cost() {
	let mut host = ToolHost::new(&script(&[usage(0.5), tool_call("Run ls")])).await;
	let parent = host.parent.clone();
	let (mut client, empty) = follow(&host, &parent).await;

	assert_eq!(empty, StartedSnapshot { sessions: Vec::new(), total: Vec::new() });

	let started = host.start("Task").await;
	let working = entry(&mut client, |entry| return entry.activity.is_some()).await;

	assert_eq!((working.session, working.activity.as_deref()), (started.clone(), Some("Run ls")));
	assert_eq!((working.cost, working.last_turn), (Some(cost(0.5)), None));
	assert!(working.since.is_some());

	host.finish(&started).await;

	let rests = entry(&mut client, |entry| return entry.last_turn.is_some()).await;
	let turn = rests.last_turn.expect("the last turn");

	assert_eq!((rests.activity, turn.stop_reason), (None, Some(StopReason::TurnEnded)), "a tool of a turn that ended");
	assert_eq!((rests.since, turn.cost), (turn.ended_at, None));

	host.call("session/settle", &started).await;
	client
		.updates_until(|update| {
			return matches!(update, Update::StartedSessionRemoved(removed) if removed.session == started);
		})
		.await;

	let settled = StartedSnapshot { sessions: Vec::new(), total: vec![cost(0.5)] };

	assert_eq!(follow(&host, &parent).await.1, settled, "it cost something all the same");

	host.fixture.restart().await;

	assert_eq!(follow(&host, &parent).await.1, settled);
}

#[tokio::test]
async fn a_request_shows_at_every_level_above_it() {
	let mut host = ToolHost::new(&script(&[])).await;
	let top = host.parent.clone();
	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;

	let (mut above, _) = follow(&host, &top).await;
	let (mut beside, _) = follow(&host, &middle).await;

	host.fixture
		.write_script(&script(&[print(&json!({ "type": "ask", "detail": "touch x" }))]));

	let bottom = host.start_under(&middle, "Bottom").await;
	let asks = entry(&mut beside, |entry| return !entry.permission_requests.is_empty()).await;

	assert_eq!(asks.session, bottom);
	assert_eq!(asks.permission_requests[0].detail.as_deref(), Some("touch x"), "the whole request");

	let hint = entry(&mut above, |entry| return !entry.waiting_below.is_empty()).await;

	assert_eq!((hint.session, hint.waiting_below), (middle.clone(), vec![bottom.clone()]));
	assert_eq!((hint.permission_requests, hint.waits_for_sessions), (Vec::new(), 1));

	let answer = json!({ "session": bottom, "request": "request", "option": "allow" });

	host.client
		.call("permission/answer", &answer)
		.await
		.expect("the answer is taken");

	entry(&mut beside, |entry| return entry.permission_requests.is_empty()).await;
	entry(&mut above, |entry| return entry.waiting_below.is_empty()).await;
}

#[tokio::test]
async fn a_session_that_others_woke_too_often_waits_for_the_person_too() {
	let mut host = ToolHost::new(&script(&[])).await;
	let top = host.parent.clone();

	host.fixture.set_wakes_in_a_row(1);

	let middle = host.start("Middle").await;
	host.until_ready(&middle).await;

	let bottom = host.start_under(&middle, "Bottom").await;
	host.until_ready(&bottom).await;
	host.finish(&middle).await;

	let (mut above, _) = follow(&host, &top).await;

	for _ in 0..2 {
		host.tool(&bottom, "message", json!({ "text": "And now?" }))
			.await
			.expect("the middle one gets it");
	}

	host.finish(&middle).await;

	let held = entry(&mut above, |entry| return entry.paused == Some(QueuePause::WokenTooOften)).await;

	assert_eq!((held.session, held.waits_for_sessions), (middle, 1), "it has not finished");
}

/// The cost changes 50 times in a second and shows a few times. The request after it
/// does not wait for the next time.
#[tokio::test]
async fn the_cost_shows_at_most_once_a_second_and_a_request_at_once() {
	const CHANGES: u32 = 50;

	let mut steps: Vec<Value> = (1..=CHANGES)
		.flat_map(|change| return [usage(f64::from(change)), json!({ "sleep": 20 })])
		.collect();

	steps.push(print(&json!({ "type": "ask" })));

	let mut host = ToolHost::new(&script(&steps)).await;
	let parent = host.parent.clone();
	let (mut client, _) = follow(&host, &parent).await;

	host.start("Task").await;

	let updates = client
		.updates_until(|update| {
			return matches!(update, Update::StartedSession(entry) if !entry.permission_requests.is_empty());
		})
		.await;

	let costs = updates
		.iter()
		.filter(|update| return matches!(update, Update::StartedSession(entry) if entry.cost.is_some()))
		.count();

	let last = updates.last();

	assert!(costs <= 6, "{costs} updates for {CHANGES} changes");
	assert!(matches!(last, Some(Update::StartedSession(entry)) if entry.cost == Some(cost(f64::from(CHANGES)))));

	let is_last_total = |update: &Update| {
		return matches!(update, Update::StartedTotal(total) if total.total == [cost(f64::from(CHANGES))]);
	};

	// The total follows, although nothing changes any more, unless its time came just before the request.
	if !updates.iter().any(is_last_total) {
		client.updates_until(is_last_total).await;
	}
}

#[tokio::test]
async fn a_client_that_comes_back_gets_what_it_missed() {
	let mut host = ToolHost::new(&script(&[])).await;
	let parent = host.parent.clone();
	let topic = format!("started/{parent}");
	let mut client = host.fixture.client().await;

	client.subscribe_from(&topic, None).await;

	let sequence = client.next_numbered().await.sequence;

	drop(client);
	tokio::time::sleep(Duration::from_millis(50)).await;

	let started = host.start("Task").await;

	host.finish(&started).await;

	let mut client = host.fixture.client().await;

	client.subscribe_from(&topic, Some(sequence)).await;

	let rests = entry(&mut client, |entry| return entry.last_turn.is_some()).await;

	assert_eq!(rests.session, started);
}

/// What a client made of all updates once nothing changes any more is what a new
/// client gets. The costs and the tools of several sessions change at moments that
/// have nothing to do with the second of the topic, and the last change of each one
/// can fall anywhere in it.
#[tokio::test]
async fn a_client_ends_with_the_last_value_of_everything() {
	const SESSIONS: u32 = 6;

	let mut host = ToolHost::new(&script(&[])).await;
	let parent = host.parent.clone();
	let (mut client, mut shown) = follow(&host, &parent).await;

	for session in 0..SESSIONS {
		let steps: Vec<Value> = (1..=12_u32)
			.flat_map(|change| {
				// Between 1 and 211 milliseconds, in another order for each session.
				let pause = (session * 97 + change * 89) % 211 + 1;
				let next =
					if change % 3 == 0 { tool_call(&format!("Tool {change}")) } else { usage(f64::from(change)) };

				return [next, json!({ "sleep": pause })];
			})
			.collect();

		host.fixture.write_script(&script(&steps));

		let started = host.start(&format!("Task {session}")).await;
		host.until_ready(&started).await;
	}

	let quiet = Duration::from_millis(2500);

	while let Ok(update) = tokio::time::timeout(quiet, client.next_update()).await {
		match update {
			Update::StartedSession(entry) => {
				shown.sessions.retain(|old| return old.session != entry.session);
				shown.sessions.push(entry);
			}
			Update::StartedSessionRemoved(removed) => {
				shown.sessions.retain(|old| return old.session != removed.session);
			}
			Update::StartedTotal(total) => shown.total = total.total,
			other => panic!("an update of another topic: {other:?}"),
		}
	}

	let (_, mut fresh) = follow(&host, &parent).await;

	for snapshot in [&mut shown, &mut fresh] {
		snapshot.sessions.sort_by_key(|entry| return entry.session.to_string());
	}

	assert_eq!(shown, fresh);
	assert_eq!(fresh.sessions.len(), 6);
	assert!(fresh.sessions.iter().all(|entry| return entry.cost == Some(cost(11.0))));
}
