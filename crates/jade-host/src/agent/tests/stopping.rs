//! A host that stops only when no session works (T-0158).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::script::text;
use super::support::AGENT;
use super::support::Client;
use super::support::Fixture;
use crate::session_store::RequestFailure;
use crate::test_support::within;
use jade_protocol::HostSessions;
use jade_protocol::SessionPromptError;
use jade_protocol::Update;
use jade_protocol::error_code;
use jade_protocol::method::reason::HostStopping;
use jade_protocol::method::reason::SessionsWorking;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

const IDLE: HostSessions = HostSessions { working: 0, waiting_for_person: 0, starting: 0 };

/// Reads updates until the session waits for the person, or no longer does.
async fn until_waiting(client: &mut Client, waiting: bool) {
	client
		.updates_until(|update| {
			return matches!(
				update,
				Update::SessionDetails(details) if details.waiting_for_person == Some(waiting)
			);
		})
		.await;
}

#[tokio::test]
async fn a_session_that_works_or_waits_for_the_person_keeps_the_host_running() {
	let script = json!({
		"prompt": [print(&json!({ "type": "ask" }))],
		"answer": [done("turnEnded")],
	});

	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let waiting = client.create("first").await;

	assert_eq!(fixture.sessions.work(), IDLE, "a session with an agent and no turn has no work");

	client.prompt(&waiting.identifier, "Go").await.expect("the prompt is sent");
	until_waiting(&mut client, true).await;

	// The agent of the next session starts now, and never answers.
	fixture.write_script(&json!({ "prompt": [text("working")] }));

	let working = client.create("second").await;
	client.prompt(&working.identifier, "Go").await.expect("the prompt is sent");

	let sessions = HostSessions { working: 1, waiting_for_person: 1, starting: 0 };

	assert_eq!(fixture.sessions.work(), sessions);
	assert_eq!(fixture.sessions.close_when_idle(), Err(SessionsWorking { sessions }));

	// The refusal changed nothing: the answer reaches the agent, and it goes on.
	let answer = json!({ "session": waiting.identifier, "request": "request", "option": "allow" });
	client.call("permission/answer", &answer).await.expect("the answer is taken");
	client.updates_until(ends_turn).await;

	let sessions = HostSessions { working: 1, ..IDLE };

	assert_eq!(fixture.sessions.close_when_idle(), Err(SessionsWorking { sessions }));
}

#[tokio::test]
async fn a_host_that_is_about_to_stop_takes_no_new_work() {
	let fixture = Fixture::new(&json!({ "prompt": [text("working")] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	assert_eq!(fixture.sessions.close_when_idle(), Ok(()));

	let prompt = client.prompt(&session.identifier, "Go").await;
	let create = client
		.call("session/create", &json!({ "project": "first", "agent": AGENT }))
		.await;

	for refused in [prompt, create] {
		assert_eq!(refused.expect_err("the host stops").code, error_code::HOST_STOPPING);
	}

	assert_eq!(fixture.sessions.work(), IDLE);
	assert_eq!(fixture.sessions.list().sessions.len(), 1, "no session was created");
	assert_eq!(fixture.sessions.close_when_idle(), Ok(()), "a second request to stop agrees too");
}

/// The prompts and the request to stop arrive at once, and some agents have to
/// start before their turn does. Either the host goes on and has every turn, or
/// it stops and took none. The turns never end, so a turn that it took and did
/// not count would show.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_turn_starts_between_the_look_at_the_sessions_and_the_stop() {
	const ROUNDS: u32 = 6;
	const SESSIONS: usize = 4;

	for round in 0..ROUNDS {
		let fixture = Fixture::new(&json!({ "prompt": [text("working")] }));
		let mut client = fixture.client().await;
		let together = Arc::new(Barrier::new(SESSIONS + 1));
		let mut prompts = JoinSet::new();

		for index in 0..SESSIONS {
			let session = client.create("first").await;

			if index % 2 == 0 {
				client
					.call("session/close", &json!({ "session": session.identifier }))
					.await
					.expect("the agent ends");
			}

			let sessions = fixture.sessions.clone();
			let together = Arc::clone(&together);

			prompts.spawn(async move {
				together.wait().await;

				return sessions.prompt(&session.identifier, Vec::new()).await.map(drop);
			});
		}

		together.wait().await;

		for _ in 0..round {
			tokio::task::yield_now().await;
		}

		let stopped = fixture.sessions.close_when_idle();
		let prompts = within(prompts.join_all()).await;

		if stopped.is_ok() {
			let refused = SessionPromptError::from(HostStopping {});

			let all_refused = prompts
				.iter()
				.all(|prompt| return matches!(prompt, Err(RequestFailure::Rejected(reason)) if *reason == refused));

			assert!(all_refused, "{prompts:?}");
			assert_eq!(fixture.sessions.work(), IDLE);

			continue;
		}

		assert!(prompts.iter().all(Result::is_ok), "{prompts:?}");
		assert_eq!(fixture.sessions.work().working, SESSIONS as u64);
	}
}
