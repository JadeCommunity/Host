//! The identifiers of the session model. Each one is a type of its own, so
//! that a session's identifier cannot be passed where a message's is expected.

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::fmt;

macro_rules! identifier {
	(
		$(#[doc = $documentation:literal])*
		$name:ident
	) => {
		$(#[doc = $documentation])*
		#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
		#[serde(transparent)]
		pub struct $name(pub String);

		impl $name {
			#[must_use]
			pub fn new(value: impl Into<String>) -> Self {
				return Self(value.into());
			}

			#[must_use]
			pub fn as_str(&self) -> &str {
				return &self.0;
			}
		}

		impl fmt::Display for $name {
			fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
				return formatter.write_str(&self.0);
			}
		}
	};
}

identifier! {
	/// Jade's identifier of a session. The host makes it when the session
	/// enters the index, and it never changes (D-0071). The agent's own
	/// identifier is an [`AgentSessionIdentifier`], kept beside it.
	SessionIdentifier
}

identifier! {
	/// The identifier that an agent gives a session. It is unique only inside
	/// that agent, and a fork or a resume can change it (D-0071).
	AgentSessionIdentifier
}

identifier! {
	/// The identifier of an agent, as its plugin's manifest declares it
	/// (D-0044).
	AgentIdentifier
}

identifier! {
	/// The identifier of a plugin, as its manifest declares it.
	PluginIdentifier
}

identifier! {
	/// The identifier of a project, which the host makes when a folder is
	/// added (D-0045).
	ProjectIdentifier
}

identifier! {
	/// The identifier of a message, unique inside its session.
	MessageIdentifier
}

identifier! {
	/// The identifier of an image of a message, unique inside its session. The
	/// host makes it (T-0022).
	ImageIdentifier
}

identifier! {
	/// The identifier of a tool call, unique inside its session.
	ToolCallIdentifier
}

identifier! {
	/// The identifier of a diff, unique inside its session.
	DiffIdentifier
}

identifier! {
	/// The agent's own name for a step of a plan, such as the number of a task
	/// of Claude Code. Clients may ignore it (D-0098).
	PlanEntryIdentifier
}

identifier! {
	/// The identifier of a configuration option, unique inside its session.
	ConfigurationOptionIdentifier
}

identifier! {
	/// The identifier of a permission request, unique inside its session.
	PermissionRequestIdentifier
}

identifier! {
	/// The identifier of one option of a permission request, unique inside the
	/// request.
	PermissionOptionIdentifier
}

identifier! {
	/// The identifier of a question that an agent asks the person, unique
	/// inside its session (D-0080).
	QuestionIdentifier
}

identifier! {
	/// The identifier of one option of a question, unique inside the question.
	QuestionOptionIdentifier
}
