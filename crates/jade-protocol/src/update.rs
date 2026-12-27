//! The payload of `subscription/update` (D-0083).

use crate::Agent;
use crate::ChangesSnapshot;
use crate::ConfigurationOptionsUpdate;
use crate::DiffUpdate;
use crate::MessageChunk;
use crate::MessageUpdate;
use crate::PermissionRequestUpdate;
use crate::PlanUpdate;
use crate::PluginSettings;
use crate::Project;
use crate::ProjectIdentifier;
use crate::QuestionUpdate;
use crate::QueueUpdate;
use crate::QueuedPromptUpdate;
use crate::Session;
use crate::SessionDetailsUpdate;
use crate::SessionIdentifier;
use crate::SessionMarks;
use crate::SessionSnapshot;
use crate::SlashCommandsUpdate;
use crate::StartedEntry;
use crate::StartedSnapshot;
use crate::StartedTotal;
use crate::ToolCallUpdate;
use crate::TurnUpdate;
use crate::UsageUpdate;
use crate::ViewsSnapshot;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The update of kind `index/sessionRemoved`: a session left the index, as when it
/// was deleted. That of kind `started/sessionRemoved` says that one settled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionRemoved {
	pub session: SessionIdentifier,
}

/// The update of kind `index/snapshot`: every session of the index, which
/// replaces the list the client had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IndexSnapshot {
	pub sessions: Vec<Session>,
}

/// The update of kind `agents/snapshot`: every agent, which replaces the list
/// the client had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentsSnapshot {
	pub agents: Vec<Agent>,
}

/// The update of kind `projects/projectRemoved`: a project left the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRemoved {
	pub project: ProjectIdentifier,
}

/// The update of kind `projects/snapshot`: every project, which replaces the
/// list the client had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsSnapshot {
	pub projects: Vec<Project>,
}

/// The update of kind `settings/snapshot`: the settings of every plugin and of
/// the host, which replace those the client had.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSnapshot {
	pub plugins: Vec<PluginSettings>,

	/// The settings of the host itself (T-0200). Absent from a host that is older
	/// than the field.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub host: Option<PluginSettings>,
}

open_union! {
	/// One update of a topic, the payload of `subscription/update` (D-0083).
	///
	/// One type covers every topic, and the member `kind` says what the update
	/// is. A kind starts with the topic it travels on: `session/` for the
	/// topic `session/<identifier>`, `started/` for the topic
	/// `started/<identifier>`, `changes/` for a topic that starts so, then
	/// `index/`, `agents/`, `projects/`, `settings/` and `views/`.
	///
	/// An update of a kind that this version does not know decodes to
	/// `Unknown` and keeps its members (D-0071).
	pub enum Update(tag = "kind") {
		/// Fields of the session changed.
		SessionDetails(SessionDetailsUpdate) = "session/details",

		/// A message was added, or its content replaced.
		SessionMessage(MessageUpdate) = "session/message",

		/// A piece of a streaming message, which appends to it.
		SessionMessageChunk(MessageChunk) = "session/messageChunk",

		/// A tool call was added or changed.
		SessionToolCall(ToolCallUpdate) = "session/toolCall",

		/// A diff was added or replaced.
		SessionDiff(DiffUpdate) = "session/diff",

		/// The plan was replaced.
		SessionPlan(PlanUpdate) = "session/plan",

		/// The configuration options were replaced.
		SessionConfigurationOptions(ConfigurationOptionsUpdate) = "session/configurationOptions",

		/// The slash commands were replaced.
		SessionSlashCommands(SlashCommandsUpdate) = "session/slashCommands",

		/// The usage was replaced.
		SessionUsage(UsageUpdate) = "session/usage",

		/// The turn changed state.
		SessionTurn(TurnUpdate) = "session/turn",

		/// A permission request was added or replaced.
		SessionPermissionRequest(PermissionRequestUpdate) = "session/permissionRequest",

		/// A question was added or replaced.
		SessionQuestion(QuestionUpdate) = "session/question",

		/// A prompt joined the queue, or its content changed.
		SessionQueuedPrompt(QueuedPromptUpdate) = "session/queuedPrompt",

		/// A prompt was removed from the queue, the order changed, or the queue
		/// paused or goes on.
		SessionQueue(QueueUpdate) = "session/queue",

		/// The whole state of the session.
		SessionSnapshot(Box<SessionSnapshot>) = "session/snapshot",

		/// What a started session does changed, or the session started one more. It
		/// replaces the entry of the same session whole. When only the activity or the
		/// cost changed, it comes at most once a second.
		StartedSession(StartedEntry) = "started/session",

		/// A started session settled, so its entry goes.
		StartedSessionRemoved(SessionRemoved) = "started/sessionRemoved",

		/// What all sessions under this one cost changed, at most once a second.
		StartedTotal(StartedTotal) = "started/total",

		/// What every started session does.
		StartedSnapshot(StartedSnapshot) = "started/snapshot",

		/// A session entered the index, or changed, as when its state changed.
		/// It replaces the session with the same identifier whole.
		IndexSession(Session) = "index/session",

		/// A session left the index.
		IndexSessionRemoved(SessionRemoved) = "index/sessionRemoved",

		/// Every session of the index.
		IndexSnapshot(IndexSnapshot) = "index/snapshot",

		/// An agent was added or changed. It replaces the agent with the same
		/// identifier whole.
		Agent(Agent) = "agents/agent",

		/// Every agent.
		AgentsSnapshot(AgentsSnapshot) = "agents/snapshot",

		/// A project was added or changed. It replaces the project with the
		/// same identifier whole.
		Project(Project) = "projects/project",

		/// A project was removed.
		ProjectRemoved(ProjectRemoved) = "projects/projectRemoved",

		/// Every project.
		ProjectsSnapshot(ProjectsSnapshot) = "projects/snapshot",

		/// The settings of a plugin changed. They replace the settings of the
		/// plugin with the same identifier whole.
		SettingsPlugin(PluginSettings) = "settings/plugin",

		/// A setting of the host changed. They replace its settings whole.
		SettingsHost(PluginSettings) = "settings/host",

		/// The settings of every plugin and of the host.
		SettingsSnapshot(SettingsSnapshot) = "settings/snapshot",

		/// What the list of the sessions shows of the changes of one.
		ViewsMarks(SessionMarks) = "views/marks",

		/// Every view and every mark.
		ViewsSnapshot(ViewsSnapshot) = "views/snapshot",

		/// What a plugin says about the changes of a session.
		ChangesSnapshot(ChangesSnapshot) = "changes/snapshot",
	}
}
