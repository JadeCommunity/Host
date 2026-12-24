//! The one table that turns what the host answered into the words of the interface.

use jade_client::RequestError;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::QuestionStatus;
use jade_protocol::method::PermissionAnswerError;
use jade_protocol::method::ProjectAddError;
use jade_protocol::method::QuestionAnswerError;
use jade_protocol::method::SessionCancelError;
use jade_protocol::method::SessionCreateError;
use jade_protocol::method::SessionDeleteError;
use jade_protocol::method::SessionOpenError;
use jade_protocol::method::SessionPromptError;
use jade_protocol::method::SessionSetConfigurationOptionError;
use jade_protocol::method::SessionSettleError;
use jade_protocol::method::SettingSetError;
use jade_protocol::method::reason::AgentNotFound;
use jade_protocol::method::reason::AgentNotReady;
use jade_protocol::method::reason::AnswerInvalid;
use jade_protocol::method::reason::ConfigurationOptionNotFound;
use jade_protocol::method::reason::ConfigurationOptionValueInvalid;
use jade_protocol::method::reason::FolderNotFound;
use jade_protocol::method::reason::HostStopping;
use jade_protocol::method::reason::ModeNotOffered;
use jade_protocol::method::reason::ModelNotOffered;
use jade_protocol::method::reason::NameEmpty;
use jade_protocol::method::reason::PermissionOptionNotFound;
use jade_protocol::method::reason::PermissionRequestNotFound;
use jade_protocol::method::reason::PermissionRequestNotPending;
use jade_protocol::method::reason::PluginNotFound;
use jade_protocol::method::reason::ProjectFolderMissing;
use jade_protocol::method::reason::ProjectNotFound;
use jade_protocol::method::reason::QuestionNotFound;
use jade_protocol::method::reason::QuestionNotPending;
use jade_protocol::method::reason::SessionNotFound;
use jade_protocol::method::reason::SessionNotOpen;
use jade_protocol::method::reason::SettingNotFound;
use jade_protocol::method::reason::SettingSetInFile;
use jade_protocol::method::reason::SettingValueInvalid;
use jade_protocol::method::reason::TurnRunning;

use crate::shell::Refusal;

/// A reason for which the host refuses a request, in the words of the interface.
pub trait Reason {
	fn words(&self) -> String;
}

impl Reason for SessionNotFound {
	fn words(&self) -> String {
		return "This session is no longer on the host".to_owned();
	}
}

impl Reason for SessionNotOpen {
	fn words(&self) -> String {
		return "No agent runs this session".to_owned();
	}
}

impl Reason for TurnRunning {
	fn words(&self) -> String {
		return "The agent is still working on a turn".to_owned();
	}
}

impl Reason for HostStopping {
	fn words(&self) -> String {
		return "The host is stopping, so it did not take this".to_owned();
	}
}

impl Reason for ConfigurationOptionNotFound {
	fn words(&self) -> String {
		return "The agent no longer offers this setting".to_owned();
	}
}

impl Reason for ConfigurationOptionValueInvalid {
	fn words(&self) -> String {
		return "The agent does not take this value".to_owned();
	}
}

impl Reason for ProjectNotFound {
	fn words(&self) -> String {
		return "This project is no longer on the host".to_owned();
	}
}

impl Reason for ProjectFolderMissing {
	fn words(&self) -> String {
		return format!("The folder {} no longer exists", self.folder);
	}
}

impl Reason for FolderNotFound {
	fn words(&self) -> String {
		return format!("{} is not a folder on the host", self.folder);
	}
}

impl Reason for NameEmpty {
	fn words(&self) -> String {
		return "The name is empty".to_owned();
	}
}

impl Reason for ModelNotOffered {
	fn words(&self) -> String {
		return "The agent no longer offers this model".to_owned();
	}
}

impl Reason for ModeNotOffered {
	fn words(&self) -> String {
		return "The agent no longer offers this mode".to_owned();
	}
}

impl Reason for AgentNotFound {
	fn words(&self) -> String {
		return format!("No plugin offers the agent {}", self.agent);
	}
}

impl Reason for AgentNotReady {
	fn words(&self) -> String {
		return self
			.hint
			.clone()
			.unwrap_or_else(|| return format!("The agent {} cannot start a session yet", self.agent));
	}
}

impl Reason for PermissionRequestNotFound {
	fn words(&self) -> String {
		return "The agent no longer asks this".to_owned();
	}
}

impl Reason for PermissionRequestNotPending {
	fn words(&self) -> String {
		if self.status == PermissionRequestStatus::Answered {
			return "Someone answered this first".to_owned();
		}

		return "The turn ended before this was answered".to_owned();
	}
}

impl Reason for PermissionOptionNotFound {
	fn words(&self) -> String {
		return "The agent does not offer this option".to_owned();
	}
}

impl Reason for QuestionNotFound {
	fn words(&self) -> String {
		return "The agent no longer asks this".to_owned();
	}
}

impl Reason for QuestionNotPending {
	fn words(&self) -> String {
		if self.status == QuestionStatus::Answered {
			return "Someone answered this first".to_owned();
		}

		return "The turn ended before this was answered".to_owned();
	}
}

impl Reason for AnswerInvalid {
	fn words(&self) -> String {
		return "The agent does not take this answer".to_owned();
	}
}

impl Reason for PluginNotFound {
	fn words(&self) -> String {
		return format!("The host no longer has the plugin {}", self.plugin);
	}
}

impl Reason for SettingNotFound {
	fn words(&self) -> String {
		return "The plugin no longer has this setting".to_owned();
	}
}

impl Reason for SettingSetInFile {
	fn words(&self) -> String {
		return "The configuration file sets this, so it cannot change here".to_owned();
	}
}

impl Reason for SettingValueInvalid {
	fn words(&self) -> String {
		let mut characters = self.problem.chars();

		// The host writes the problem to follow a colon, so it starts in lower case.
		return characters.next().map_or_else(String::new, |first| {
			return first.to_uppercase().chain(characters).collect();
		});
	}
}

/// Gives each error of a method the words of its reasons.
macro_rules! reasons {
	($($error:ident { $($reason:ident),+ $(,)? })+) => {
		$(
			impl Reason for $error {
				fn words(&self) -> String {
					return match self {
						$(Self::$reason(reason) => reason.words(),)+
					};
				}
			}
		)+
	};
}

reasons! {
	SessionOpenError { SessionNotFound, ProjectFolderMissing, AgentNotReady }
	SessionCreateError { ProjectNotFound, ProjectFolderMissing, AgentNotFound, AgentNotReady, ModelNotOffered, ModeNotOffered, HostStopping }
	ProjectAddError { FolderNotFound, NameEmpty }
	SessionPromptError { SessionNotFound, SessionNotOpen, TurnRunning, ProjectFolderMissing, AgentNotReady, HostStopping }
	SessionCancelError { SessionNotFound, SessionNotOpen }
	SessionSettleError { SessionNotFound }
	SessionDeleteError { SessionNotFound }
	PermissionAnswerError { SessionNotFound, PermissionRequestNotFound, PermissionRequestNotPending, PermissionOptionNotFound }
	QuestionAnswerError { SessionNotFound, QuestionNotFound, QuestionNotPending, AnswerInvalid }
	SessionSetConfigurationOptionError {
		SessionNotFound,
		SessionNotOpen,
		ConfigurationOptionNotFound,
		ConfigurationOptionValueInvalid,
		ProjectFolderMissing,
		AgentNotReady,
		HostStopping,
	}
	SettingSetError { PluginNotFound, SettingNotFound, SettingSetInFile, SettingValueInvalid }
}

/// Why `error` stopped a request, for the person.
pub fn refusal<E>(error: RequestError<E>) -> Refusal
where
	E: Reason,
{
	let words = match error {
		RequestError::Method(reason) => reason.words(),
		RequestError::Host(error) => format!("The host could not do it: {}", error.message),
		RequestError::HostRestarted => "The host restarted before it answered, so this was not sent again".to_owned(),
		RequestError::VersionNotSupported(_) => "The host speaks another version of the protocol".to_owned(),
		RequestError::Stopped => "The application lost its connection to the host".to_owned(),
		RequestError::InvalidParameters(_) | RequestError::InvalidResult(_) => {
			"The host answered in a form that this version does not read".to_owned()
		}
	};

	return Refusal::new(words);
}
