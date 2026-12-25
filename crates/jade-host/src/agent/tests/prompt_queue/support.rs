//! A session whose turns last until a test ends them.

use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::ContentBlock;
use jade_protocol::ErrorObject;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::PromptQueue;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionSnapshot;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use serde_json::Value;
use serde_json::json;
use std::fs;

/// The file in the folder of the project where the agent keeps what it reads. It
/// outlives the agent and its host.
const KEPT: &str = "kept.jsonl";

/// An agent that keeps each prompt and asks for permission, so its turn runs
/// until the test answers with [`QueuedSession::finish`] or cancels. `answered` is what
/// it does after the answer.
pub fn script(answered: &Value) -> Value {
	return json!({
		"start": [print(&json!({ "type": "session", "identifier": "agent-1" }))],
		"prompt": [{ "keep": KEPT }, print(&json!({ "type": "ask" }))],
		"answer": [answered],
		"cancel": [done("cancelled")],
	});
}

/// The same agent, whose turns finish.
pub fn finishing() -> Value {
	return script(&done("turnEnded"));
}

/// The blocks of a prompt with one text.
pub fn text(text: &str) -> Value {
	return json!([{ "type": "text", "text": text }]);
}

/// The texts of `content`, one after the other.
pub fn text_of(content: &[ContentBlock]) -> String {
	return content
		.iter()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) => Some(text.text.as_str()),
				_ => None,
			};
		})
		.collect();
}

/// The texts of the prompts that wait in `queue`, in their order.
pub fn waiting(queue: &PromptQueue) -> Vec<String> {
	return queue.prompts.iter().map(|prompt| return text_of(&prompt.content)).collect();
}

/// The texts of the person's messages in a transcript.
pub fn sent(snapshot: &SessionSnapshot) -> Vec<String> {
	return snapshot
		.transcript
		.iter()
		.filter_map(|entry| {
			return match entry {
				TranscriptEntry::Message(message) if message.role == MessageRole::User => {
					Some(text_of(&message.content))
				}
				_ => None,
			};
		})
		.collect();
}

/// A session of a fixture, a client that follows it, and the queue as this
/// client builds it from the updates.
pub struct QueuedSession {
	pub fixture: Fixture,
	pub client: Client,
	pub session: SessionIdentifier,
	pub queue: PromptQueue,
}

impl QueuedSession {
	pub async fn new(script: &Value) -> Self {
		let fixture = Fixture::new(script);
		let mut client = fixture.client().await;
		let session = client.create("first").await.identifier;

		return Self { fixture, client, session, queue: PromptQueue::default() };
	}

	/// A session whose turn with the prompt `first` runs, and whose queue has
	/// `prompts`. Returns the messages of these too.
	pub async fn with_prompts(script: &Value, prompts: &[&str]) -> (Self, Vec<MessageIdentifier>) {
		let mut queue = Self::new(script).await;
		let mut messages = Vec::with_capacity(prompts.len());

		queue.prompt("first").await;
		queue.until_asked().await;

		for prompt in prompts {
			messages.push(queue.prompt(prompt).await.message);
		}

		return (queue, messages);
	}

	/// Sends a prompt with one text.
	pub async fn prompt(&mut self, prompt: &str) -> SessionPromptResult {
		return self.send(&text(prompt)).await.expect("the host takes the prompt");
	}

	pub async fn send(&mut self, blocks: &Value) -> Result<SessionPromptResult, ErrorObject> {
		let result = self
			.client
			.call("session/prompt", &json!({ "session": self.session, "prompt": blocks }))
			.await?;

		return Ok(serde_json::from_value(result).expect("the result decodes"));
	}

	/// Calls a method with `parameters` besides the session.
	pub async fn call(&mut self, method: &str, mut parameters: Value) -> Result<Value, ErrorObject> {
		parameters["session"] = json!(self.session);

		return self.client.call(method, &parameters).await;
	}

	pub async fn call_ok(&mut self, method: &str, parameters: Value) {
		self.call(method, parameters)
			.await
			.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
	}

	/// Reads updates until one matches, and returns them.
	pub async fn until(&mut self, matches: impl FnMut(&Update) -> bool) -> Vec<Update> {
		let updates = self.client.updates_until(matches).await;

		for update in &updates {
			self.queue.apply(update);
		}

		return updates;
	}

	/// Waits until the agent got the prompt of the turn and asks.
	pub async fn until_asked(&mut self) -> Vec<Update> {
		return self
			.until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details) if details.waiting_for_person == Some(true)
				);
			})
			.await;
	}

	/// Waits until the session no longer works.
	pub async fn until_rest(&mut self) -> Vec<Update> {
		return self
			.until(|update| return matches!(update, Update::SessionDetails(details) if details.state.is_some()))
			.await;
	}

	/// Answers the agent, which ends its turn as the script says.
	pub async fn finish(&mut self) {
		self.call_ok("permission/answer", json!({ "request": "request", "option": "allow" }))
			.await;
	}

	/// The session as a client that opens it now sees it.
	pub async fn snapshot(&self) -> SessionSnapshot {
		let mut client = self.fixture.client().await;
		client.subscribe_from(&format!("session/{}", self.session), None).await;

		let Update::SessionSnapshot(snapshot) = client.next_update().await else {
			panic!("a new client starts with a snapshot");
		};

		return *snapshot;
	}

	/// What the agents read as prompts, oldest first, over every host.
	pub fn read_by_agents(&self) -> Vec<Value> {
		return fs::read_to_string(self.fixture.folder("first").join(KEPT))
			.unwrap_or_default()
			.lines()
			.map(|line| return serde_json::from_str(line).expect("the agent keeps lines of JSON"))
			.collect();
	}

	/// The texts of the prompts that the agents got.
	pub fn prompts_of_agents(&self) -> Vec<String> {
		return self
			.read_by_agents()
			.iter()
			.map(|line| return line["text"].as_str().unwrap_or_default().to_owned())
			.collect();
	}

	/// Follows the session on the host that runs now, from a snapshot.
	pub async fn follow_again(&mut self) -> SessionSnapshot {
		self.client = self.fixture.client().await;
		self.client.subscribe_from(&format!("session/{}", self.session), None).await;

		let Update::SessionSnapshot(snapshot) = self.client.next_update().await else {
			panic!("a new client starts with a snapshot");
		};

		self.queue = snapshot.queue.clone();

		return *snapshot;
	}
}
