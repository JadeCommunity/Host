//! The methods of the host protocol in M-0001, as types: for each one its
//! name, its parameters, its result and its errors (D-0071). Behaviour lives
//! in the host.
//!
//! A method's own errors travel as a JSON-RPC error whose code names the
//! reason and whose data holds the reason with its fields. The errors of
//! JSON-RPC and of the socket, in [`crate::error_code`], apply to every method
//! besides its own.
//!
//! Each method is a type that implements [`Method`], such as [`SessionPrompt`].
//! The crate's root re-exports the types of the requests, results and errors,
//! and leaves these method types here.

pub use self::agent::AgentList;
pub use self::agent::AgentListResult;
pub use self::agent::AgentRefresh;
pub use self::agent_tool::AgentToolIntroduce;
pub use self::agent_tool::AgentToolIntroduceError;
pub use self::agent_tool::AgentToolIntroduceResult;
pub use self::agent_tool::AgentToolList;
pub use self::agent_tool::AgentToolListError;
pub use self::agent_tool::AgentToolListResult;
pub use self::agent_tool::AgentToolMessage;
pub use self::agent_tool::AgentToolMessageError;
pub use self::agent_tool::AgentToolMessageParameters;
pub use self::agent_tool::AgentToolMessageResult;
pub use self::agent_tool::AgentToolParameters;
pub use self::agent_tool::AgentToolRead;
pub use self::agent_tool::AgentToolReadError;
pub use self::agent_tool::AgentToolReadParameters;
pub use self::agent_tool::AgentToolReadResult;
pub use self::agent_tool::AgentToolStart;
pub use self::agent_tool::AgentToolStartError;
pub use self::agent_tool::AgentToolStartParameters;
pub use self::agent_tool::AgentToolStartResult;
pub use self::agent_tool::AgentToolStop;
pub use self::agent_tool::AgentToolStopError;
pub use self::agent_tool::AgentToolStopParameters;
pub use self::agent_tool::AgentToolStopResult;
pub use self::agent_tool::ReadMessage;
pub use self::agent_tool::SessionSecret;
pub use self::agent_tool::StartedSession;
pub use self::answer::PermissionAnswer;
pub use self::answer::PermissionAnswerError;
pub use self::answer::PermissionAnswerParameters;
pub use self::answer::QuestionAnswer;
pub use self::answer::QuestionAnswerError;
pub use self::answer::QuestionAnswerParameters;
pub use self::changes::ChangesParameters;
pub use self::changes::ChangesReadFile;
pub use self::changes::ChangesReadFileError;
pub use self::changes::ChangesReadFileParameters;
pub use self::changes::ChangesReadFileResult;
pub use self::changes::ChangesRefresh;
pub use self::changes::ChangesRefreshError;
pub use self::error::MethodError;
pub use self::error::NoError;
pub use self::file::FileSearchResult;
pub use self::file::ProjectSearchFiles;
pub use self::file::ProjectSearchFilesError;
pub use self::file::ProjectSearchFilesParameters;
pub use self::file::SessionSearchFiles;
pub use self::file::SessionSearchFilesError;
pub use self::file::SessionSearchFilesParameters;
pub use self::host::FailedPlugin;
pub use self::host::HostSessions;
pub use self::host::HostStatus;
pub use self::host::HostStatusResult;
pub use self::host::HostStop;
pub use self::host::HostStopError;
pub use self::host::LoadedPlugin;
pub use self::plugin::PluginSwitch;
pub use self::plugin::PluginSwitchError;
pub use self::plugin::PluginSwitchParameters;
pub use self::project::ProjectAdd;
pub use self::project::ProjectAddError;
pub use self::project::ProjectAddParameters;
pub use self::project::ProjectList;
pub use self::project::ProjectListResult;
pub use self::project::ProjectRemove;
pub use self::project::ProjectRemoveError;
pub use self::project::ProjectRemoveParameters;
pub use self::project::ProjectRename;
pub use self::project::ProjectRenameError;
pub use self::project::ProjectRenameParameters;
pub use self::project::ProjectSetMark;
pub use self::project::ProjectSetMarkError;
pub use self::project::ProjectSetMarkParameters;
pub use self::project::ProjectSetWorktrees;
pub use self::project::ProjectSetWorktreesError;
pub use self::project::ProjectSetWorktreesParameters;
pub use self::queue::QueueContinue;
pub use self::queue::QueueContinueError;
pub use self::queue::QueueEdit;
pub use self::queue::QueueEditError;
pub use self::queue::QueueEditParameters;
pub use self::queue::QueueMove;
pub use self::queue::QueueMoveError;
pub use self::queue::QueueMoveParameters;
pub use self::queue::QueueRemove;
pub use self::queue::QueueRemoveError;
pub use self::queue::QueueSendNow;
pub use self::queue::QueueSendNowError;
pub use self::queue::QueuedContent;
pub use self::queue::QueuedImage;
pub use self::queue::QueuedPromptParameters;
pub use self::session::ModelChoice;
pub use self::session::SessionBringBack;
pub use self::session::SessionBringBackError;
pub use self::session::SessionCancel;
pub use self::session::SessionCancelError;
pub use self::session::SessionCancelStarted;
pub use self::session::SessionCancelStartedError;
pub use self::session::SessionClose;
pub use self::session::SessionCloseError;
pub use self::session::SessionCreate;
pub use self::session::SessionCreateError;
pub use self::session::SessionCreateParameters;
pub use self::session::SessionDelete;
pub use self::session::SessionDeleteError;
pub use self::session::SessionDeleteOutcome;
pub use self::session::SessionDeleteResult;
pub use self::session::SessionList;
pub use self::session::SessionListResult;
pub use self::session::SessionOpen;
pub use self::session::SessionOpenError;
pub use self::session::SessionParameters;
pub use self::session::SessionPrompt;
pub use self::session::SessionPromptError;
pub use self::session::SessionPromptParameters;
pub use self::session::SessionPromptResult;
pub use self::session::SessionReadImage;
pub use self::session::SessionReadImageError;
pub use self::session::SessionReadImageParameters;
pub use self::session::SessionReadWorktreeOutput;
pub use self::session::SessionReadWorktreeOutputError;
pub use self::session::SessionReadWorktreeOutputParameters;
pub use self::session::SessionSetConfigurationOption;
pub use self::session::SessionSetConfigurationOptionError;
pub use self::session::SessionSetConfigurationOptionParameters;
pub use self::session::SessionSettle;
pub use self::session::SessionSettleError;
pub use self::setting::SettingList;
pub use self::setting::SettingListResult;
pub use self::setting::SettingSet;
pub use self::setting::SettingSetError;
pub use self::setting::SettingSetParameters;
pub use self::socket::Initialize;
pub use self::socket::Subscribe;
pub use self::socket::SubscribeError;
pub use self::socket::Unsubscribe;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub mod reason;

mod agent;
mod agent_tool;
mod answer;
mod changes;
mod error;
mod file;
mod host;
mod plugin;
mod project;
mod queue;
mod session;
mod setting;
mod socket;

/// A method of the host protocol: its name and the types of its request,
/// response and errors.
pub trait Method {
	/// The name in the `method` member of the request.
	const NAME: &'static str;

	/// Whether the request changes state on the host. Such a request carries an
	/// idempotency key, beside `method`, so that a retry runs once (D-0041).
	const CHANGES_STATE: bool;

	/// The `params` of the request.
	type Parameters: Serialize + DeserializeOwned + JsonSchema;

	/// The `result` of a successful response.
	type Result: Serialize + DeserializeOwned + JsonSchema;

	/// The errors of the method itself.
	type Error: MethodError + JsonSchema;
}

/// The parameters of a method that takes none. A request sends them as `{}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Empty {}
