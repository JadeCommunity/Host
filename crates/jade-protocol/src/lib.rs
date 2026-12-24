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
pub use self::method::FailedPlugin;
pub use self::method::HostSessions;
pub use self::method::HostStatusResult;
pub use self::method::HostStopError;
pub use self::method::LoadedPlugin;
pub use self::method::ModelChoice;
pub use self::method::PermissionAnswerError;
pub use self::method::PermissionAnswerParameters;
pub use self::method::ProjectAddError;
pub use self::method::ProjectAddParameters;
pub use self::method::ProjectListResult;
pub use self::method::ProjectRemoveError;
pub use self::method::ProjectRemoveParameters;
pub use self::method::ProjectRenameError;
pub use self::method::ProjectRenameParameters;
pub use self::method::QuestionAnswerError;
pub use self::method::QuestionAnswerParameters;
pub use self::method::SessionBringBackError;
pub use self::method::SessionCancelError;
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
pub use self::method::SessionSetConfigurationOptionError;
pub use self::method::SessionSetConfigurationOptionParameters;
pub use self::method::SessionSettleError;
pub use self::method::SettingListResult;
pub use self::method::SettingSetError;
pub use self::method::SettingSetParameters;
pub use self::method::SubscribeError;
pub use self::model::Agent;
pub use self::model::AgentIdentifier;
pub use self::model::AgentModel;
pub use self::model::AgentOffer;
pub use self::model::AgentSessionIdentifier;
pub use self::model::AgentState;
pub use self::model::Answerer;
pub use self::model::ArgumentsSettingControl;
pub use self::model::ArgumentsSettingValue;
pub use self::model::BooleanControl;
pub use self::model::BooleanSettingControl;
pub use self::model::BooleanSettingValue;
pub use self::model::BooleanValue;
pub use self::model::ChoiceAnswer;
pub use self::model::ChoiceInput;
pub use self::model::ConfigurationOption;
pub use self::model::ConfigurationOptionCategory;
pub use self::model::ConfigurationOptionChoice;
pub use self::model::ConfigurationOptionControl;
pub use self::model::ConfigurationOptionIdentifier;
pub use self::model::ConfigurationOptionValue;
pub use self::model::ConfigurationOptionsUpdate;
pub use self::model::ConfirmationAnswer;
pub use self::model::ConfirmationInput;
pub use self::model::ContentBlock;
pub use self::model::Cost;
pub use self::model::Diff;
pub use self::model::DiffIdentifier;
pub use self::model::DiffUpdate;
pub use self::model::DismissedAnswer;
pub use self::model::Icon;
pub use self::model::IntegerSettingControl;
pub use self::model::IntegerSettingValue;
pub use self::model::MessageChunk;
pub use self::model::MessageIdentifier;
pub use self::model::MessageRole;
pub use self::model::MessageUpdate;
pub use self::model::NumberSettingControl;
pub use self::model::NumberSettingValue;
pub use self::model::PermissionOption;
pub use self::model::PermissionOptionIdentifier;
pub use self::model::PermissionOptionKind;
pub use self::model::PermissionRequest;
pub use self::model::PermissionRequestIdentifier;
pub use self::model::PermissionRequestStatus;
pub use self::model::PermissionRequestUpdate;
pub use self::model::Plan;
pub use self::model::PlanEntry;
pub use self::model::PlanEntryIdentifier;
pub use self::model::PlanEntryPriority;
pub use self::model::PlanEntryStatus;
pub use self::model::PlanUpdate;
pub use self::model::PluginIdentifier;
pub use self::model::PluginSettings;
pub use self::model::Project;
pub use self::model::ProjectIdentifier;
pub use self::model::PromptContent;
pub use self::model::Question;
pub use self::model::QuestionAnswer;
pub use self::model::QuestionIdentifier;
pub use self::model::QuestionInput;
pub use self::model::QuestionOption;
pub use self::model::QuestionOptionIdentifier;
pub use self::model::QuestionStatus;
pub use self::model::QuestionUpdate;
pub use self::model::SelectControl;
pub use self::model::SelectValue;
pub use self::model::Session;
pub use self::model::SessionDetailsUpdate;
pub use self::model::SessionError;
pub use self::model::SessionIdentifier;
pub use self::model::SessionSnapshot;
pub use self::model::SessionState;
pub use self::model::Setting;
pub use self::model::SettingChoice;
pub use self::model::SettingControl;
pub use self::model::SettingSource;
pub use self::model::SettingValue;
pub use self::model::SlashCommand;
pub use self::model::SlashCommandsUpdate;
pub use self::model::StopReason;
pub use self::model::SvgIcon;
pub use self::model::TextAnswer;
pub use self::model::TextContent;
pub use self::model::TextInput;
pub use self::model::TextSettingControl;
pub use self::model::TextSettingValue;
pub use self::model::Timestamp;
pub use self::model::ToolCall;
pub use self::model::ToolCallCategory;
pub use self::model::ToolCallIdentifier;
pub use self::model::ToolCallStatus;
pub use self::model::ToolCallUpdate;
pub use self::model::TranscriptEntry;
pub use self::model::TranscriptMessage;
pub use self::model::Turn;
pub use self::model::TurnState;
pub use self::model::TurnTimes;
pub use self::model::TurnUpdate;
pub use self::model::Usage;
pub use self::model::UsageUpdate;
pub use self::model::VariablesSettingControl;
pub use self::model::VariablesSettingValue;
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
pub use self::topic::INDEX_TOPIC;
pub use self::topic::PROJECTS_TOPIC;
pub use self::topic::SESSION_TOPIC_PREFIX;
pub use self::topic::SETTINGS_TOPIC;
pub use self::topic::Topic;
pub use self::topic::UnknownTopicName;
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
