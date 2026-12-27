use super::permission;
use super::question;
use super::shortening::MAXIMUM_COMMAND_LENGTH;
use super::shortening::MAXIMUM_NAME_LENGTH;
use super::shortening::shorten_text;
use super::shortening::shorten_words;
use crate::plugin::CallError;
use crate::plugin::bindings::exports::jade::host::driver::Action;
use jade_protocol::ContentBlock;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::Question;
use jade_protocol::QuestionStatus;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::Update;
use serde::de::DeserializeOwned;

/// What a driver asks the host to do (`driver.action` in `wit/host.wit`),
/// after the host checked it.
#[derive(Debug, Clone, PartialEq)]
pub enum DriverAction {
	/// Publish an update of the session. It is of a `session/` kind that the
	/// driver may send, and it names the session of the call. The title and
	/// the command of a tool call are no longer than what it carries.
	Emit(Box<Update>),

	/// Write the bytes to the standard input of the agent's process.
	Write(Vec<u8>),

	/// Ask the person for permission. The request is pending, and its texts and
	/// its answers are no more than what a request carries.
	AskPermission(Box<PermissionRequest>),

	/// Ask the person a question. The question is pending, and its texts and its
	/// options are no more than what a question carries.
	AskQuestion(Box<Question>),

	/// End the turn, with the reason the agent gave, if any.
	EndTurn(Option<StopReason>),

	/// The agent needs the person to sign in to it. The text is the plugin's
	/// hint for the person.
	SignInRequired(String),

	/// Stop the agent's process.
	Stop,
}

const HOST_IMAGES: &str = "the update has an image, which only the host adds, because it keeps the bytes";

const HOST_SENDERS: &str = "the update names the senders of a message, and only the host knows which session wrote it";

const HOST_DETAILS: &str = "the update sets the state of the session, whether it settles or waits for the person or its error, which the host keeps";

/// Why the host refused an action, without the plugin and the position.
struct Refusal {
	action: &'static str,
	reason: String,
}

/// Checks the actions that the plugin `plugin` returned for `session`, in
/// order. The first one that the host refuses makes the whole list an error.
pub(in crate::plugin) fn decode_actions(
	actions: Vec<Action>,
	plugin: &str,
	session: &SessionIdentifier,
) -> Result<Vec<DriverAction>, CallError> {
	let mut decoded = Vec::with_capacity(actions.len());

	for (index, action) in actions.into_iter().enumerate() {
		let action = decode(action, session).map_err(|refusal| {
			return CallError::InvalidAction {
				plugin: plugin.to_owned(),
				action: refusal.action,
				position: index + 1,
				reason: refusal.reason,
			};
		})?;

		decoded.push(action);
	}

	return Ok(decoded);
}

fn decode(action: Action, session: &SessionIdentifier) -> Result<DriverAction, Refusal> {
	return match action {
		Action::Emit(json) => {
			let mut update = parse::<Update>(&json, "the update").map_err(|reason| return refuse("emit", reason))?;

			check_update(&update, session).map_err(|reason| return refuse("emit", reason))?;
			shorten_tool_call(&mut update);

			Ok(DriverAction::Emit(Box::new(update)))
		}
		Action::Write(bytes) => Ok(DriverAction::Write(bytes)),
		Action::AskPermission(json) => {
			let mut request = parse::<PermissionRequest>(&json, "the permission request")
				.map_err(|reason| return refuse("ask-permission", reason))?;

			if request.status != PermissionRequestStatus::Pending {
				return Err(refuse(
					"ask-permission",
					format!("the permission request is {}, not pending", request.status),
				));
			}

			permission::bound(&mut request).map_err(|reason| return refuse("ask-permission", reason))?;

			Ok(DriverAction::AskPermission(Box::new(request)))
		}
		Action::AskQuestion(json) => {
			let mut question =
				parse::<Question>(&json, "the question").map_err(|reason| return refuse("ask-question", reason))?;

			if question.status != QuestionStatus::Pending {
				return Err(refuse("ask-question", format!("the question is {}, not pending", question.status)));
			}

			question::bound(&mut question).map_err(|reason| return refuse("ask-question", reason))?;

			Ok(DriverAction::AskQuestion(Box::new(question)))
		}
		Action::EndTurn(json) => {
			let reason = json
				.map(|json| return parse::<StopReason>(&json, "the stop reason"))
				.transpose()
				.map_err(|reason| return refuse("end-turn", reason))?;

			Ok(DriverAction::EndTurn(reason))
		}
		Action::SignInRequired(hint) => Ok(DriverAction::SignInRequired(hint)),
		Action::Stop => Ok(DriverAction::Stop),
	};
}

const fn refuse(action: &'static str, reason: String) -> Refusal {
	return Refusal { action, reason };
}

fn parse<T>(json: &str, what: &str) -> Result<T, String>
where
	T: DeserializeOwned,
{
	return serde_json::from_str(json).map_err(|error| return format!("{what} does not decode: {error}"));
}

/// Checks that the driver may send `update` for `session`. The turn, the
/// requests to the person, the state of the session, its images, its queue and
/// its snapshot are the host's: the other actions and the host make them.
fn check_update(update: &Update, session: &SessionIdentifier) -> Result<(), String> {
	let named = updated_session(update)?;

	if named != session {
		return Err(format!("the update names the session {named}, and the call is for the session {session}"));
	}

	if content_of(update)
		.iter()
		.any(|block| return matches!(block, ContentBlock::Image(_)))
	{
		return Err(HOST_IMAGES.to_owned());
	}

	if matches!(update, Update::SessionMessage(message) if !message.senders.is_empty()) {
		return Err(HOST_SENDERS.to_owned());
	}

	return Ok(());
}

/// Shortens the title and the command of a tool call.
///
/// The command says how much of it is missing. The title only ends with an
/// ellipsis, because nobody decides anything by it, and the command has it whole.
fn shorten_tool_call(update: &mut Update) {
	let Update::SessionToolCall(tool_call) = update else {
		return;
	};

	if let Some(title) = &mut tool_call.title {
		shorten_words(title, MAXIMUM_NAME_LENGTH);
	}

	if let Some(command) = &mut tool_call.command {
		shorten_text(&mut command.text, &mut command.characters_left_out, MAXIMUM_COMMAND_LENGTH);
	}
}

/// The blocks of a message or of a tool call that `update` gives.
fn content_of(update: &Update) -> &[ContentBlock] {
	return match update {
		Update::SessionMessage(message) => message.content.as_deref().unwrap_or_default(),
		Update::SessionMessageChunk(chunk) => std::slice::from_ref(&chunk.content),
		Update::SessionToolCall(tool_call) => tool_call.content.as_deref().unwrap_or_default(),
		_ => &[],
	};
}

/// The session that `update` names, when it is of a kind that a driver sends.
fn updated_session(update: &Update) -> Result<&SessionIdentifier, String> {
	return match update {
		Update::SessionDetails(details) => {
			if details.state.is_some()
				|| details.settles_after_turn.is_some()
				|| details.queue_paused.is_some()
				|| details.woken_too_often.is_some()
				|| details.waiting_for_person.is_some()
				|| details.error.is_some()
			{
				return Err(HOST_DETAILS.to_owned());
			}

			Ok(&details.session)
		}
		Update::SessionMessage(message) => Ok(&message.session),
		Update::SessionMessageChunk(chunk) => Ok(&chunk.session),
		Update::SessionToolCall(tool_call) => Ok(&tool_call.session),
		Update::SessionDiff(diff) => Ok(&diff.session),
		Update::SessionPlan(plan) => Ok(&plan.session),
		Update::SessionConfigurationOptions(options) => Ok(&options.session),
		Update::SessionSlashCommands(commands) => Ok(&commands.session),
		Update::SessionUsage(usage) => Ok(&usage.session),
		Update::SessionTurn(_)
		| Update::SessionPermissionRequest(_)
		| Update::SessionQuestion(_)
		| Update::SessionQueuedPrompt(_)
		| Update::SessionQueue(_)
		| Update::SessionSnapshot(_) => Err(format!("the kind {} is the host's", update.tag())),
		Update::Unknown(unknown) => Err(format!("the kind {} is not one that the host knows", unknown.tag)),
		Update::StartedSession(_)
		| Update::StartedSessionRemoved(_)
		| Update::StartedTotal(_)
		| Update::StartedSnapshot(_)
		| Update::IndexSession(_)
		| Update::IndexSessionRemoved(_)
		| Update::IndexSnapshot(_)
		| Update::Agent(_)
		| Update::AgentsSnapshot(_)
		| Update::Project(_)
		| Update::ProjectRemoved(_)
		| Update::ProjectsSnapshot(_)
		| Update::SettingsPlugin(_)
		| Update::SettingsHost(_)
		| Update::SettingsSnapshot(_)
		| Update::ViewsMarks(_)
		| Update::ViewsSnapshot(_)
		| Update::ChangesSnapshot(_) => Err(format!("the kind {} is not an update of a session", update.tag())),
	};
}
