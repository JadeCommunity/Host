//! A started session that the database does not give (T-0226).

use super::support::ToolHost;
use super::support::working_script;
use crate::agent::tests::unreadable::Unreadable;
use crate::agent::tests::unreadable::assert_unread;
use jade_protocol::QueuePause;
use serde_json::json;

#[tokio::test]
async fn a_report_of_a_session_that_cannot_be_read_waits_until_it_can() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	host.finish(&started).await;
	host.fixture.restart().await;
	host.client = host.fixture.client().await;

	let unreadable = Unreadable::new(&host.fixture, &started);

	let refused = host.client.call("queue/continue", &json!({ "session": parent })).await;
	let error = refused.clone().expect_err("the report would be left out");

	assert_unread("queue/continue", refused);
	assert!(error.message.contains("\"Task\""), "it says which session: {error:?}");
	assert_eq!(host.waiting().await, (vec![started.clone()], Some(QueuePause::HostStopped)));

	// The agent of the parent hears why it cannot read the session. A change of an option starts it, without a turn.
	let value = json!({ "type": "select", "value": "small" });

	host.client
		.call("session/set_config_option", &json!({ "session": parent, "option": "model", "value": value }))
		.await
		.expect("the agent starts");

	assert_unread("read", host.tool(&parent, "read", json!({ "session": started, "messages": 1 })).await);
	assert_unread(
		"message",
		host.tool(&parent, "message", json!({ "session": started, "text": "More" }))
			.await,
	);

	let list = host.tool(&parent, "list", json!({})).await.expect("the list comes");
	let error = list["sessions"][0]["error"].as_str().expect("the list says why");

	assert!(error.starts_with("the host could not read the session \"Task\""), "{error}");

	unreadable.mend();
	host.call("queue/continue", &parent).await;

	let [report] = host.until_reported(1).await.try_into().expect("one report");

	assert!(report.starts_with("Report of the session \"Task\""), "{report}");
}
