//! The place of a prompt of the person among the messages of started sessions.

use super::support::ToolHost;
use super::support::working_script;
use jade_protocol::ContentBlock;
use jade_protocol::SessionIdentifier;
use serde_json::json;

/// The first texts of the prompts that wait in the queue of the parent, in order,
/// and only the last line of each.
async fn waiting(host: &ToolHost) -> Vec<String> {
	return host
		.snapshot(&host.parent)
		.await
		.queue
		.prompts
		.iter()
		.map(|prompt| {
			let ContentBlock::Text(text) = &prompt.content[0] else {
				panic!("a text: {prompt:?}");
			};

			return text.text.lines().last().unwrap_or_default().to_owned();
		})
		.collect();
}

/// A parent that works, with a message of the session that it started in its queue.
async fn host_with_a_message() -> (ToolHost, SessionIdentifier) {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();

	host.prompt(&parent, "Lead").await;

	let started = host.start("Task").await;

	ask(&mut host, &started, "First question").await;

	return (host, started);
}

async fn ask(host: &mut ToolHost, started: &SessionIdentifier, text: &str) {
	host.tool(started, "message", json!({ "text": text }))
		.await
		.expect("the parent gets it");
}

#[tokio::test]
async fn a_prompt_of_the_person_goes_before_the_messages_of_started_sessions() {
	let (mut host, started) = host_with_a_message().await;
	let parent = host.parent.clone();

	host.prompt(&parent, "One").await;
	ask(&mut host, &started, "Second question").await;
	host.prompt(&parent, "Two").await;

	assert_eq!(waiting(&host).await, ["One", "Two", "> First question", "> Second question"]);

	host.finish(&parent).await;
	host.wait_until("the next turn", |host| return host.read_by_agents().contains(&"One".to_owned()))
		.await;
}

/// A client that follows the session sees the same order as one that opens it.
#[tokio::test]
async fn an_order_that_the_person_made_stays() {
	let (mut host, _) = host_with_a_message().await;
	let parent = host.parent.clone();

	host.prompt(&parent, "One").await;

	let prompts = host.snapshot(&parent).await.queue.prompts;

	host.client
		.call("queue/move", &json!({ "session": parent, "message": prompts[1].message, "before": prompts[0].message }))
		.await
		.expect("the message moves up");

	host.prompt(&parent, "Two").await;

	assert_eq!(waiting(&host).await, ["> First question", "One", "Two"]);
}
