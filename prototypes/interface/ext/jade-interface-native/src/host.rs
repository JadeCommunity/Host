use std::env;
use std::path::PathBuf;

use jade_client::Client;
use jade_client::ClientConfiguration;
use jade_client::ConnectionState;
use jade_client::LiveSession;
use jade_client::ProfileLists;
use jade_protocol::ContentBlock;
use jade_protocol::PromptContent;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::TextContent;
use jade_protocol::TranscriptEntry;
use jade_protocol::TurnState;
use jade_protocol::method::SessionCreate;
use jade_protocol::method::SessionCreateParameters;
use jade_protocol::method::SessionOpen;
use jade_protocol::method::SessionParameters;
use jade_protocol::method::SessionPrompt;
use jade_protocol::method::SessionPromptParameters;
use nsh_core::prelude::*;

/// The state of the connection to the host.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ConnectionReading {
	pub label: String,

	pub connected: bool,
}

/// One session of the sidebar.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SessionRow {
	pub identifier: String,
	pub title: String,
	pub agent: String,
	pub state: String,
	pub waiting_for_person: bool,
}

/// One entry of the transcript.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TranscriptRow {
	pub identifier: String,

	/// `user`, `assistant`, `toolCall`, `diff` or `unknown`.
	pub kind: String,

	pub text: String,
}

/// The transcript of the open session.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TranscriptReading {
	pub session: Option<String>,
	pub running: bool,
	pub rows: Vec<TranscriptRow>,
}

#[derive(Debug, Clone, Default)]
struct Connected {
	client: Option<Client>,
	lists: Option<ProfileLists>,
}

/// The local host, through `jade-client`.
#[module]
pub struct Host;

#[module]
impl Host {
	/// Connects to the host. Later calls change nothing.
	pub async fn connect() -> Result<(), String> {
		if global::<Connected>().get_untracked().client.is_some() {
			return Ok(());
		}

		let configuration = match env::var_os("JADE_STATE_DIRECTORY") {
			Some(directory) => ClientConfiguration::in_state_directory(&PathBuf::from(directory)),
			None => ClientConfiguration::at_default_location().ok_or("no state directory: set HOME")?,
		};

		let client = Client::start(configuration);
		let lists = ProfileLists::start(&client);

		global::<Connected>().set(Connected { client: Some(client.clone()), lists: Some(lists.clone()) });

		let mut state = client.watch_state();
		let mut sessions = lists.sessions.watch();

		loop {
			global::<ConnectionReading>().set(connection_reading(*state.borrow_and_update()));
			global::<Vec<SessionRow>>().set(sessions.borrow_and_update().entries.iter().map(session_row).collect());

			tokio::select! {
				changed = state.changed() => changed.map_err(|error| return error.to_string())?,
				changed = sessions.changed() => changed.map_err(|error| return error.to_string())?,
			}
		}
	}

	/// The state of the connection.
	pub async fn connection() -> Signal<ConnectionReading> {
		return global::<ConnectionReading>();
	}

	/// The sessions of the profile.
	pub async fn sessions() -> Signal<Vec<SessionRow>> {
		return global::<Vec<SessionRow>>();
	}

	/// The transcript of the open session.
	pub async fn transcript() -> Signal<TranscriptReading> {
		return global::<TranscriptReading>();
	}

	/// Creates a session with the first project and the first agent, and gives its identifier.
	pub async fn create_session() -> Result<String, String> {
		let connected = global::<Connected>().get_untracked();
		let (Some(client), Some(lists)) = (connected.client, connected.lists) else {
			return Err("not connected".to_owned());
		};

		let project = lists.projects.entries().into_iter().next().ok_or("the host has no project")?;
		let agent = lists.agents.entries().into_iter().next().ok_or("the host has no agent")?;
		let parameters =
			SessionCreateParameters { project: project.identifier, agent: agent.identifier, model: None };
		let session = client.request::<SessionCreate>(&parameters).await.map_err(|error| return error.to_string())?;

		return Ok(session.identifier.to_string());
	}

	/// Opens a session and follows its transcript until another one opens.
	pub async fn follow(session: String) -> Result<(), String> {
		let client = global::<Connected>().get_untracked().client.ok_or("not connected")?;
		let identifier = SessionIdentifier::new(session.clone());
		let live = LiveSession::start(&client, identifier.clone());
		let mut reading = live.watch();

		global::<TranscriptReading>().set(TranscriptReading {
			session: Some(session.clone()),
			..TranscriptReading::default()
		});

		client
			.request::<SessionOpen>(&SessionParameters { session: identifier })
			.await
			.map_err(|error| return error.to_string())?;

		while global::<TranscriptReading>().get_untracked().session.as_ref() == Some(&session) {
			let next = reading.borrow_and_update().state.as_ref().map(transcript_reading);

			if let Some(next) = next {
				global::<TranscriptReading>().set(next);
			}

			if reading.changed().await.is_err() {
				break;
			}
		}

		return Ok(());
	}

	/// Sends a prompt to a session.
	pub async fn prompt(session: String, text: String) -> Result<(), String> {
		let client = global::<Connected>().get_untracked().client.ok_or("not connected")?;
		let parameters = SessionPromptParameters {
			session: SessionIdentifier::new(session),
			prompt: vec![PromptContent::Text(TextContent::new(text))],
		};

		client.request::<SessionPrompt>(&parameters).await.map_err(|error| return error.to_string())?;

		return Ok(());
	}
}

fn connection_reading(state: ConnectionState) -> ConnectionReading {
	let label = match state {
		ConnectionState::Connecting => "Connecting",
		ConnectionState::Connected => "Connected",
		ConnectionState::Reconnecting { .. } => "Host not reachable",
		ConnectionState::VersionNotSupported(_) => "Host version not supported",
	};

	return ConnectionReading { label: label.to_owned(), connected: state == ConnectionState::Connected };
}

fn session_row(session: &Session) -> SessionRow {
	return SessionRow {
		identifier: session.identifier.to_string(),
		title: session.title.clone().unwrap_or_else(|| return "New session".to_owned()),
		agent: session.agent.to_string(),
		state: session.state.as_str().to_owned(),
		waiting_for_person: session.waiting_for_person,
	};
}

fn transcript_reading(snapshot: &SessionSnapshot) -> TranscriptReading {
	return TranscriptReading {
		session: Some(snapshot.details.identifier.to_string()),
		running: snapshot.turn.state != TurnState::Idle,
		rows: snapshot.transcript.iter().map(transcript_row).collect(),
	};
}

fn transcript_row(entry: &TranscriptEntry) -> TranscriptRow {
	return match entry {
		TranscriptEntry::Message(message) => TranscriptRow {
			identifier: message.identifier.to_string(),
			kind: message.role.as_str().to_owned(),
			text: text_of(&message.content),
		},
		TranscriptEntry::ToolCall(call) => TranscriptRow {
			identifier: call.identifier.to_string(),
			kind: "toolCall".to_owned(),
			text: call.title.clone(),
		},
		TranscriptEntry::Diff(diff) => TranscriptRow {
			identifier: diff.identifier.to_string(),
			kind: "diff".to_owned(),
			text: diff.path.clone(),
		},
		TranscriptEntry::Unknown(_) => TranscriptRow { kind: "unknown".to_owned(), ..TranscriptRow::default() },
	};
}

fn text_of(content: &[ContentBlock]) -> String {
	return content
		.iter()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) => Some(text.text.as_str()),
				ContentBlock::Thinking(_) | ContentBlock::Unknown(_) => None,
			};
		})
		.collect();
}
