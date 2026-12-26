//! What stopping, settling and deleting a session do to those that it started.

use super::support::FamilyHost;
use super::support::ends_turn_of;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::Update;
use std::collections::BTreeMap;
use std::time::Duration;

const SETTLED: (SessionState, bool) = (SessionState::Settled, false);

#[tokio::test]
async fn the_index_says_who_started_a_session() {
	let host = FamilyHost::new().await;
	let [first, second] = &host.started;

	// Sessions of the same millisecond are in no certain order.
	let parents: BTreeMap<_, _> = host
		.fixture
		.sessions
		.list()
		.sessions
		.into_iter()
		.map(|session| return (session.identifier, session.parent))
		.collect();

	assert_eq!(
		parents,
		BTreeMap::from([
			(host.parent.clone(), None),
			(first.clone(), Some(host.parent.clone())),
			(second.clone(), Some(host.parent.clone())),
		])
	);
}

#[tokio::test]
async fn cancelling_a_session_leaves_those_that_it_started_and_the_other_way_round() {
	let mut host = FamilyHost::new().await;
	let parent = host.parent.clone();
	let [working, resting] = host.started.clone();

	host.work(&parent).await;
	host.work(&working).await;
	host.call("session/cancel", &parent).await;
	host.until_rest(&parent).await;

	assert!(host.works(&working), "the started session goes on");

	host.work(&parent).await;
	host.call("session/cancel_started", &parent).await;

	let updates = host.client.updates_until(|update| return ends_turn_of(update, &working)).await;

	assert!(matches!(
		updates.last(),
		Some(Update::SessionTurn(turn)) if turn.stop_reason == Some(StopReason::Cancelled)
	));

	assert!(host.works(&parent), "the parent goes on");
	assert!(!host.fixture.sessions.has_agent(&resting), "no agent starts for a session that rests");
}

#[tokio::test]
async fn a_session_settles_with_those_that_it_started_once_none_of_them_works() {
	let mut host = FamilyHost::new().await;
	let parent = host.parent.clone();
	let [first, second] = host.started.clone();

	for session in [&parent, &first, &second] {
		host.work(session).await;
	}

	host.call("session/settle", &parent).await;
	host.finish(&first).await;
	host.finish(&parent).await;

	assert_eq!(host.state(&parent), (SessionState::Active, true), "one still works");
	assert_eq!(host.state(&first), (SessionState::Active, false), "it can still get a message");

	host.finish(&second).await;

	for session in [&parent, &first, &second] {
		host.until_settled(session).await;

		assert_eq!(host.state(session), SETTLED);
	}

	// Their agents have nothing more to do.
	while [&parent, &first, &second]
		.into_iter()
		.any(|session| return host.fixture.sessions.has_agent(session))
	{
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
}

#[tokio::test]
async fn a_session_that_rests_waits_with_settling_and_can_come_back() {
	let mut host = FamilyHost::new().await;
	let parent = host.parent.clone();
	let [first, second] = host.started.clone();

	host.work(&first).await;
	host.call("session/settle", &parent).await;

	assert_eq!(host.state(&parent), (SessionState::Active, true));

	host.call("session/bring_back", &parent).await;
	host.finish(&first).await;

	assert_eq!(host.state(&parent), (SessionState::Active, false));

	host.call("session/settle", &parent).await;

	for session in [&parent, &first, &second] {
		assert_eq!(host.state(session), SETTLED, "nothing works, so all settle at once");
	}
}

#[tokio::test]
async fn a_deleted_session_does_not_wait_and_those_that_it_started_settle_after_their_turn() {
	let mut host = FamilyHost::new().await;
	let parent = host.parent.clone();
	let [working, resting] = host.started.clone();

	host.work(&working).await;
	host.call("session/delete", &parent).await;

	assert_eq!(host.state(&parent), SETTLED);
	assert_eq!(host.state(&resting), SETTLED);
	assert_eq!(host.state(&working), (SessionState::Working, true));

	host.finish(&working).await;

	assert_eq!(host.state(&working), SETTLED);
}
