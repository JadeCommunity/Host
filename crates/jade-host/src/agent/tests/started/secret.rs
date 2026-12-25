//! The secret by which the host knows whose agent asks.

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::tests::script::done;
use crate::agent::tests::script::error_of;
use crate::agent::tests::script::texts_of;
use jade_protocol::Session;
use jade_protocol::SessionSecret;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;

/// The variables of an agent, written to the reply.
fn telling_script(output: &str) -> Value {
	let variables = ["JADE_SESSION_SECRET", "JADE_SOCKET", "JADE_PROGRAM"]
		.map(|name| return json!({ "variable": { "name": name, "output": output } }));

	let mut script = working_script();
	script["prompt"] = json!(variables);

	return script;
}

#[tokio::test]
async fn an_agent_finds_the_host_and_no_client_sees_its_secret() {
	let mut script = telling_script("reply");
	script["prompt"].as_array_mut().expect("steps").push(done("turnEnded"));

	let mut host = ToolHost::new(&script).await;
	let parent = host.parent.clone();
	let secret = host.fixture.sessions.secret(&parent).expect("the agent has a secret");

	host.prompt(&parent, "Tell me").await;

	let updates = host.until(|update| return super::support::ends_turn_of(update, &parent)).await;
	let told = texts_of(&updates, "reply-0").pop().expect("the agent tells its variables");

	assert!(told.starts_with("[secret of the session]/"), "the agent has a secret: {told}");
	assert!(told.ends_with("/nonexistent/jade"), "{told}");
	assert!(!told.contains(secret.reveal()));
	assert!(!format!("{secret:?}").contains(secret.reveal()));
}

/// The plugin does not ask for the tools, because the commands of its agent would
/// get the secret too.
#[tokio::test]
async fn an_agent_whose_plugin_does_not_ask_gets_no_secret() {
	let host = ToolHost::new(&working_script()).await;
	let mut client = host.fixture.client().await;

	let session: Session = client
		.call_ok("session/create", &json!({ "project": "first", "agent": "old" }))
		.await;

	assert!(host.fixture.sessions.has_agent(&session.identifier));
	assert!(host.fixture.sessions.secret(&session.identifier).is_none());
}

#[tokio::test]
async fn an_error_of_an_agent_does_not_show_its_secret() {
	let mut script = telling_script("standardError");
	script["prompt"].as_array_mut().expect("steps").push(json!({ "exit": 1 }));

	let mut host = ToolHost::new(&script).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Tell me").await;

	let updates = host.until(|update| return error_of(update).is_some()).await;
	let error = updates.last().and_then(error_of).expect("the session shows an error");

	assert_eq!(error.standard_error[0], "[secret of the session]");
}

#[tokio::test]
async fn a_secret_ends_with_its_agent_and_an_unknown_one_says_nothing() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let secret = host.fixture.sessions.secret(&parent).expect("the agent has a secret");

	host.call("session/close", &parent).await;

	for secret in [secret, SessionSecret::new("guessed")] {
		let refused = host
			.client
			.call("agent_tool/list", &json!({ "secret": secret }))
			.await
			.expect_err("no agent has it");

		assert_eq!(refused.code, error_code::CALLER_NOT_FOUND);
		assert!(!format!("{refused:?}").contains(secret.reveal()));
	}

	host.prompt(&parent, "Again").await;

	assert!(host.fixture.sessions.secret(&parent).is_some(), "the next agent has another");
}
