//! A session with others that its agent started.

use crate::agent::Sessions;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::script::text;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::AgentToolStartResult;
use jade_protocol::ContentBlock;
use jade_protocol::ErrorObject;
use jade_protocol::MessageSender;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::SessionState;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::Update;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::time::Duration;

/// An agent that asks in each turn, so the turn runs until the test answers or
/// cancels it.
pub fn script() -> Value {
	return json!({
		"start": [print(&json!({ "type": "session", "identifier": "agent-1" }))],
		"prompt": [print(&json!({ "type": "ask" }))],
		"answer": [done("turnEnded")],
		"cancel": [done("cancelled")],
	});
}

/// A host with a session and two others that its agent started.
pub struct FamilyHost {
	pub fixture: Fixture,
	pub client: Client,
	pub parent: SessionIdentifier,
	pub started: [SessionIdentifier; 2],
}

impl FamilyHost {
	/// The database says who started whom, and the host that starts then reads it.
	pub async fn new() -> Self {
		let mut fixture = Fixture::new(&script());
		let mut client = fixture.client().await;

		let parent = client.create("first").await.identifier;
		let started = [client.create("first").await.identifier, client.create("first").await.identifier];

		let database = fixture.session_folders().with_file_name(DATABASE_FILE_NAME);
		let connection = Connection::open(database).expect("the database opens");

		for session in &started {
			connection
				.execute("UPDATE sessions SET parent = ?1 WHERE identifier = ?2", [parent.as_str(), session.as_str()])
				.expect("the parent is written");
		}

		drop(connection);
		fixture.restart().await;

		let mut client = fixture.client().await;

		for session in std::iter::once(&parent).chain(&started) {
			client.subscribe(session).await;
		}

		return Self { fixture, client, parent, started };
	}

	/// The session as the index has it.
	pub fn details(&self, session: &SessionIdentifier) -> Session {
		return self.fixture.sessions.open(session).expect("the session exists");
	}

	/// The state of the session, and whether it is to settle later.
	pub fn state(&self, session: &SessionIdentifier) -> (SessionState, bool) {
		let Session { state, settles_after_turn, .. } = self.details(session);

		return (state, settles_after_turn);
	}

	/// Calls a method that names only a session.
	pub async fn call(&mut self, method: &str, session: &SessionIdentifier) {
		self.client
			.call(method, &json!({ "session": session }))
			.await
			.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
	}

	/// Starts a turn, which runs until [`finish`](Self::finish) or a cancel.
	pub async fn work(&mut self, session: &SessionIdentifier) {
		self.client.prompt(session, "Work").await.expect("the prompt is sent");

		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session && details.waiting_for_person == Some(true)
				);
			})
			.await;
	}

	/// Lets the turn of the session finish.
	pub async fn finish(&mut self, session: &SessionIdentifier) {
		let answer = json!({ "session": session, "request": "request", "option": "allow" });

		self.client
			.call("permission/answer", &answer)
			.await
			.expect("the answer is taken");

		self.until_rest(session).await;
	}

	/// Waits until the turn of the session ended and nothing follows it.
	pub async fn until_rest(&mut self, session: &SessionIdentifier) {
		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session
							&& details.state.as_ref().is_some_and(|state| return *state != SessionState::Working)
				);
			})
			.await;
	}

	/// Waits until the session settled.
	pub async fn until_settled(&mut self, session: &SessionIdentifier) {
		if self.details(session).state == SessionState::Settled {
			return;
		}

		self.client
			.updates_until(|update| {
				return matches!(
					update,
					Update::SessionDetails(details)
						if details.session == *session && details.state == Some(SessionState::Settled)
				);
			})
			.await;
	}

	/// Whether a turn runs in the session.
	pub fn works(&self, session: &SessionIdentifier) -> bool {
		return self.details(session).state == SessionState::Working;
	}
}

/// Whether `update` ends the turn of `session`.
pub fn ends_turn_of(update: &Update, session: &SessionIdentifier) -> bool {
	return matches!(update, Update::SessionTurn(turn) if turn.session == *session && turn.state == TurnState::Idle);
}

/// The option that a test changes to finish a turn of an agent that
/// [`working_script`] drives.
const FINISH: &str = "model";

/// The file in the folder of the project where the agents keep the prompts that
/// they read. It outlives them and their host.
const KEPT: &str = "kept.jsonl";

/// An agent that keeps each prompt and works until the test calls
/// [`ToolHost::finish`], which makes it answer, or cancels its turn. It asks
/// nothing, so it counts as working all the while.
pub fn working_script() -> Value {
	let options = json!({ "type": "options", "model": "small" });

	return json!({
		"start": [print(&json!({ "type": "session", "identifier": "agent-1" })), print(&options)],
		"prompt": [{ "keep": KEPT }],
		"configure": [text("the answer"), done("turnEnded")],
		"cancel": [done("cancelled")],
	});
}

/// A session whose agent starts others with the tools, as `jade mcp` calls them.
pub struct ToolHost {
	pub fixture: Fixture,
	pub client: Client,
	pub parent: SessionIdentifier,

	/// The sessions of the hosts that crashed. Their agents run until the test ends,
	/// and nothing of them reaches the host that runs now.
	pub crashed: Vec<Sessions>,
}

impl ToolHost {
	pub async fn new(script: &Value) -> Self {
		return Self::of(Fixture::new(script)).await;
	}

	pub async fn of(fixture: Fixture) -> Self {
		let mut client = fixture.client().await;
		let parent = client.create("first").await.identifier;
		let mut host = Self { fixture, client, parent: parent.clone(), crashed: Vec::new() };

		host.until_ready(&parent).await;

		return host;
	}

	/// Calls a tool as the agent of `caller` does.
	pub async fn tool(
		&mut self,
		caller: &SessionIdentifier,
		tool: &str,
		mut parameters: Value,
	) -> Result<Value, ErrorObject> {
		let secret = self.fixture.sessions.secret(caller).expect("the agent of the caller runs");

		parameters["secret"] = json!(secret);

		return self.client.call(&format!("agent_tool/{tool}"), &parameters).await;
	}

	/// Starts a session as the agent of the parent, and follows it from its first
	/// update.
	pub async fn start(&mut self, title: &str) -> SessionIdentifier {
		return self.start_under(&self.parent.clone(), title).await;
	}

	/// Starts a session as the agent of `caller`, and follows it from its first
	/// update.
	pub async fn start_under(&mut self, caller: &SessionIdentifier, title: &str) -> SessionIdentifier {
		let started = self
			.tool(caller, "start", json!({ "title": title, "brief": format!("Do {title}") }))
			.await
			.expect("the session starts");

		let started: AgentToolStartResult = serde_json::from_value(started).expect("the result decodes");

		self.client.subscribe(&started.session).await;

		return started.session;
	}

	/// Waits until the agent of the session read its script and gave its options.
	pub async fn until_ready(&mut self, session: &SessionIdentifier) {
		self.until(|update| {
			return matches!(update, Update::SessionConfigurationOptions(options) if options.session == *session);
		})
		.await;
	}

	/// Sends a message as the agent of the parent, and returns whether it waits.
	pub async fn message(&mut self, to: &SessionIdentifier, text: &str) -> bool {
		let parent = self.parent.clone();
		let sent = self
			.tool(&parent, "message", json!({ "session": to, "text": text }))
			.await
			.expect("the message is sent");

		return sent["queued"].as_bool().expect("the result says it");
	}

	/// The person starts a turn of `session`.
	pub async fn prompt(&mut self, session: &SessionIdentifier, text: &str) {
		self.client.prompt(session, text).await.expect("the prompt is sent");
	}

	/// Makes the agent of `session` answer and end its turn, and waits until the
	/// session knows it.
	pub async fn finish(&mut self, session: &SessionIdentifier) {
		self.ask_to_finish(session).await;
		self.until(|update| return ends_turn_of(update, session)).await;
	}

	/// Finishes the first turn of `session` on a host that took the place of one that
	/// crashed. The agent can end it before the test asks, because the host gives an
	/// agent that starts again the value of its option.
	pub async fn finish_after_crash(&mut self, session: &SessionIdentifier) {
		self.ask_to_finish(session).await;
		self.until_rest(session).await;
	}

	async fn ask_to_finish(&mut self, session: &SessionIdentifier) {
		let value = json!({ "type": "select", "value": "small" });

		while self.snapshot(session).await.configuration_options.is_empty() {
			tokio::time::sleep(Duration::from_millis(5)).await;
		}

		self.client
			.call("session/set_config_option", &json!({ "session": session, "option": FINISH, "value": value }))
			.await
			.expect("the agent hears that it is to finish");
	}

	pub async fn until(&mut self, matches: impl FnMut(&Update) -> bool) -> Vec<Update> {
		return self.client.updates_until(matches).await;
	}

	/// Calls a method that names only a session.
	pub async fn call(&mut self, method: &str, session: &SessionIdentifier) {
		self.client
			.call(method, &json!({ "session": session }))
			.await
			.unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
	}

	pub fn details(&self, session: &SessionIdentifier) -> Session {
		return self.fixture.sessions.open(session).expect("the session exists");
	}

	/// Waits until `holds` does. What it looks at changes a moment after the update
	/// that a test sees.
	pub async fn wait_until(&self, what: &str, holds: impl Fn(&Self) -> bool + Send + Sync) {
		let waiting = async {
			while !holds(self) {
				tokio::time::sleep(Duration::from_millis(5)).await;
			}
		};

		tokio::time::timeout(Duration::from_secs(20), waiting)
			.await
			.unwrap_or_else(|_| panic!("{what} did not happen"));
	}

	/// The session as a client that opens it now sees it.
	pub async fn snapshot(&self, session: &SessionIdentifier) -> SessionSnapshot {
		let mut client = self.fixture.client().await;
		client.subscribe_from(&format!("session/{session}"), None).await;

		let Update::SessionSnapshot(snapshot) = client.next_update().await else {
			panic!("a new client starts with a snapshot");
		};

		return *snapshot;
	}

	/// The texts that the agents read as prompts, oldest first, over every host.
	pub fn read_by_agents(&self) -> Vec<String> {
		return fs::read_to_string(self.fixture.folder("first").join(KEPT))
			.unwrap_or_default()
			.split_inclusive('\n')
			// An agent can be about to write the last one.
			.filter(|line| return line.ends_with('\n'))
			.map(|line| {
				let line: Value = serde_json::from_str(line).expect("the agent keeps lines of JSON");

				return line["text"].as_str().unwrap_or_default().to_owned();
			})
			.collect();
	}

	/// The reports that the agent of the parent read, one prompt after the other.
	pub fn reports(&self) -> Vec<String> {
		return self
			.read_by_agents()
			.into_iter()
			.filter(|text| return text.starts_with("Report of the session"))
			.collect();
	}

	/// Waits until the agent of the parent read `count` prompts with reports.
	pub async fn until_reported(&self, count: usize) -> Vec<String> {
		self.wait_until("the report", |host| return host.reports().len() >= count).await;

		return self.reports();
	}
}

impl ToolHost {
	/// The reports of the session `title` that agents read.
	pub fn reports_of(&self, title: &str) -> Vec<String> {
		let line = format!("Report of the session \"{title}\"");

		return self.reports().into_iter().filter(|text| return text.contains(&line)).collect();
	}

	/// Waits until `session` rests.
	pub async fn until_rest(&self, session: &SessionIdentifier) {
		self.wait_until("the rest", |host| return host.details(session).state != SessionState::Working)
			.await;
	}

	/// Waits until agents read `count` prompts with a report of the session `title`.
	pub async fn until_reports_of(&self, title: &str, count: usize) -> Vec<String> {
		self.wait_until("the report", |host| return host.reports_of(title).len() >= count)
			.await;

		return self.reports_of(title);
	}

	/// Waits until an agent read the report of the session `title`, once.
	pub async fn until_report_of(&self, title: &str) -> String {
		let [report] = self.until_reports_of(title, 1).await.try_into().expect("one report");

		return report;
	}

	pub fn state(&self, session: &SessionIdentifier) -> (SessionState, bool) {
		let details = self.details(session);

		return (details.state, details.settles_after_turn);
	}
}

/// The messages of a transcript that other sessions wrote, each with its senders
/// and its texts.
pub fn letters(snapshot: &SessionSnapshot) -> Vec<(Vec<MessageSender>, Vec<String>)> {
	return snapshot
		.transcript
		.iter()
		.filter_map(|entry| {
			let TranscriptEntry::Message(message) = entry else {
				return None;
			};

			let texts = message
				.content
				.iter()
				.filter_map(|block| {
					return match block {
						ContentBlock::Text(text) => Some(text.text.clone()),
						_ => None,
					};
				})
				.collect();

			return (!message.senders.is_empty()).then(|| return (message.senders.clone(), texts));
		})
		.collect();
}
