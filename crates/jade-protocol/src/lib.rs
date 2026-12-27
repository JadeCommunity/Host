//! Wire types of the host protocol (D-0029, D-0035, D-0041, D-0053), and the
//! session model with every method of M-0001 (D-0040, D-0071, D-0102).
//!
//! A connection carries frames. A text frame holds one JSON-RPC 2.0 message.
//! A binary frame is reserved for streams (M-0002). The first request of a
//! connection is `initialize`, where both sides agree on a protocol version
//! and exchange their capabilities. Reading and writing frames, with
//! `read_frame` and `write_frame`, needs the `framing` feature, which brings
//! tokio. A plugin built for `wasm32-wasip2` uses the model without it
//! (D-0080).
//!
//! The Rust types are the contract (D-0071). Fields travel in camelCase. A
//! receiver ignores members it does not know, and every enum of the model
//! keeps a value it does not know in a variant named `Unknown`. The module
//! [`schema`] generates the JSON Schema of the protocol from the types.

pub use self::frame::Frame;
pub use self::frame::FrameError;
pub use self::frame::HEADER_LENGTH;
pub use self::frame::MAXIMUM_PAYLOAD_LENGTH;
#[cfg(feature = "framing")]
pub use self::frame::read_frame;
#[cfg(feature = "framing")]
pub use self::frame::write_frame;
pub use self::initialize::Capabilities;
pub use self::initialize::ClientInformation;
pub use self::initialize::INITIALIZE_METHOD;
pub use self::initialize::InitializeParameters;
pub use self::initialize::InitializeResult;
pub use self::initialize::NoCommonVersion;
pub use self::initialize::ProtocolVersion;
pub use self::initialize::RunIdentifier;
pub use self::initialize::SUPPORTED_VERSIONS;
pub use self::initialize::VersionRange;
pub use self::message::ErrorObject;
pub use self::message::Message;
pub use self::message::Notification;
pub use self::message::Request;
pub use self::message::RequestIdentifier;
pub use self::message::Response;
pub use self::message::ResponsePayload;
pub use self::method::AgentListResult;
pub use self::method::AgentToolIntroduceError;
pub use self::method::AgentToolIntroduceResult;
pub use self::method::AgentToolListError;
pub use self::method::AgentToolListResult;
pub use self::method::AgentToolMessageError;
pub use self::method::AgentToolMessageParameters;
pub use self::method::AgentToolMessageResult;
pub use self::method::AgentToolParameters;
pub use self::method::AgentToolReadError;
pub use self::method::AgentToolReadParameters;
pub use self::method::AgentToolReadResult;
pub use self::method::AgentToolStartError;
pub use self::method::AgentToolStartParameters;
pub use self::method::AgentToolStartResult;
pub use self::method::AgentToolStopError;
pub use self::method::AgentToolStopParameters;
pub use self::method::AgentToolStopResult;
pub use self::method::ChangesParameters;
pub use self::method::ChangesReadFileError;
pub use self::method::ChangesReadFileParameters;
pub use self::method::ChangesReadFileResult;
pub use self::method::ChangesRefreshError;
pub use self::method::FailedPlugin;
pub use self::method::FileSearchResult;
pub use self::method::HostSessions;
pub use self::method::HostStatusResult;
pub use self::method::HostStopError;
pub use self::method::LoadedPlugin;
pub use self::method::ModelChoice;
pub use self::method::PermissionAnswerError;
pub use self::method::PermissionAnswerParameters;
pub use self::method::PluginSwitchError;
pub use self::method::PluginSwitchParameters;
pub use self::method::ProjectAddError;
pub use self::method::ProjectAddParameters;
pub use self::method::ProjectListResult;
pub use self::method::ProjectRemoveError;
pub use self::method::ProjectRemoveParameters;
pub use self::method::ProjectRenameError;
pub use self::method::ProjectRenameParameters;
pub use self::method::ProjectSearchFilesError;
pub use self::method::ProjectSearchFilesParameters;
pub use self::method::ProjectSetMarkError;
pub use self::method::ProjectSetMarkParameters;
pub use self::method::ProjectSetWorktreesError;
pub use self::method::ProjectSetWorktreesParameters;
pub use self::method::QuestionAnswerError;
pub use self::method::QuestionAnswerParameters;
pub use self::method::QueueContinueError;
pub use self::method::QueueEditError;
pub use self::method::QueueEditParameters;
pub use self::method::QueueMoveError;
pub use self::method::QueueMoveParameters;
pub use self::method::QueueRemoveError;
pub use self::method::QueueSendNowError;
pub use self::method::QueuedContent;
pub use self::method::QueuedImage;
pub use self::method::QueuedPromptParameters;
pub use self::method::ReadMessage;
pub use self::method::SessionBringBackError;
pub use self::method::SessionCancelError;
pub use self::method::SessionCancelStartedError;
pub use self::method::SessionCloseError;
pub use self::method::SessionCreateError;
pub use self::method::SessionCreateParameters;
pub use self::method::SessionDeleteError;
pub use self::method::SessionDeleteOutcome;
pub use self::method::SessionDeleteResult;
pub use self::method::SessionListResult;
pub use self::method::SessionOpenError;
pub use self::method::SessionParameters;
pub use self::method::SessionPromptError;
pub use self::method::SessionPromptParameters;
pub use self::method::SessionPromptResult;
pub use self::method::SessionReadImageError;
pub use self::method::SessionReadImageParameters;
pub use self::method::SessionReadWorktreeOutputError;
pub use self::method::SessionReadWorktreeOutputParameters;
pub use self::method::SessionSearchFilesError;
pub use self::method::SessionSearchFilesParameters;
pub use self::method::SessionSecret;
pub use self::method::SessionSetConfigurationOptionError;
pub use self::method::SessionSetConfigurationOptionParameters;
pub use self::method::SessionSettleError;
pub use self::method::SettingListResult;
pub use self::method::SettingSetError;
pub use self::method::SettingSetParameters;
pub use self::method::StartedSession;
pub use self::method::SubscribeError;
pub use self::model::*;
pub use self::open::UnknownVariant;
pub use self::subscription::SUBSCRIBE_METHOD;
pub use self::subscription::SUBSCRIPTION_CLOSED_METHOD;
pub use self::subscription::SUBSCRIPTION_UPDATE_METHOD;
pub use self::subscription::SUBSCRIPTION_UPDATE_PART_METHOD;
pub use self::subscription::SubscribeParameters;
pub use self::subscription::SubscribeResult;
pub use self::subscription::SubscriptionClosed;
pub use self::subscription::SubscriptionIdentifier;
pub use self::subscription::SubscriptionUpdate;
pub use self::subscription::SubscriptionUpdatePart;
pub use self::subscription::UNSUBSCRIBE_METHOD;
pub use self::subscription::UnsubscribeParameters;
pub use self::topic::AGENTS_TOPIC;
pub use self::topic::CHANGES_TOPIC_PREFIX;
pub use self::topic::INDEX_TOPIC;
pub use self::topic::PROJECTS_TOPIC;
pub use self::topic::SESSION_TOPIC_PREFIX;
pub use self::topic::SETTINGS_TOPIC;
pub use self::topic::STARTED_TOPIC_PREFIX;
pub use self::topic::Topic;
pub use self::topic::UnknownTopicName;
pub use self::topic::VIEWS_TOPIC;
pub use self::update::AgentsSnapshot;
pub use self::update::IndexSnapshot;
pub use self::update::ProjectRemoved;
pub use self::update::ProjectsSnapshot;
pub use self::update::SessionRemoved;
pub use self::update::SettingsSnapshot;
pub use self::update::Update;

pub mod error_code;
pub mod location;
pub mod method;
pub mod schema;

mod frame;
mod initialize;
mod message;
mod model;
mod nullable;
mod open;
mod subscription;
mod topic;
mod update;

#[cfg(test)]
mod tests;
