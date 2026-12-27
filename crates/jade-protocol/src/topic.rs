use crate::ChangesParameters;
use crate::Comparison;
use crate::PluginIdentifier;
use crate::SessionIdentifier;
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// The beginning of the name of a session's topic, which the session's
/// identifier follows.
pub const SESSION_TOPIC_PREFIX: &str = "session/";

/// The beginning of the name of the topic of the sessions that a session started,
/// which the identifier of that session follows (T-0200).
pub const STARTED_TOPIC_PREFIX: &str = "started/";

/// The name of the topic of the index.
pub const INDEX_TOPIC: &str = "index";

/// The name of the topic of the agents.
pub const AGENTS_TOPIC: &str = "agents";

/// The name of the topic of the projects.
pub const PROJECTS_TOPIC: &str = "projects";

/// The name of the topic of the plugin settings.
pub const SETTINGS_TOPIC: &str = "settings";

/// The name of the topic of the views, and of the marks on the sessions.
pub const VIEWS_TOPIC: &str = "views";

/// The beginning of the names of the topics of the changes. The identifier of the
/// plugin, the comparison and the identifier of the session follow, with `/` between them.
pub const CHANGES_TOPIC_PREFIX: &str = "changes/";

/// A topic that a client subscribes to (D-0083). Its name is what
/// `subscribe` takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Topic {
	/// `session/<identifier>`: the updates of one session and its snapshot, with
	/// Jade's identifier of the session.
	Session(SessionIdentifier),

	/// `started/<identifier>`: what the sessions do now that a session started, and
	/// what all under it cost (T-0200).
	Started(SessionIdentifier),

	/// `index`: a session entered the index, changed state or left it.
	Index,

	/// `agents`: the list of agents.
	Agents,

	/// `projects`: the list of projects.
	Projects,

	/// `settings`: the settings of the plugins.
	Settings,

	/// `views`: the views that plugins declare, and what they mark on the sessions
	/// (T-0242).
	Views,

	/// `changes/<plugin>/<comparison>/<session>`: what a view shows of the changes of a
	/// session. The host asks the plugin while a client follows the topic, so a client
	/// follows it while the view is open.
	Changes(ChangesParameters),
}

impl fmt::Display for Topic {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return match self {
			Self::Session(session) => write!(formatter, "{SESSION_TOPIC_PREFIX}{session}"),
			Self::Started(session) => write!(formatter, "{STARTED_TOPIC_PREFIX}{session}"),
			Self::Index => formatter.write_str(INDEX_TOPIC),
			Self::Agents => formatter.write_str(AGENTS_TOPIC),
			Self::Projects => formatter.write_str(PROJECTS_TOPIC),
			Self::Settings => formatter.write_str(SETTINGS_TOPIC),
			Self::Views => formatter.write_str(VIEWS_TOPIC),
			Self::Changes(ChangesParameters { plugin, session, comparison }) => {
				write!(formatter, "{CHANGES_TOPIC_PREFIX}{plugin}/{comparison}/{session}")
			}
		};
	}
}

/// A name that is not the name of a topic.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{name} is not the name of a topic")]
pub struct UnknownTopicName {
	pub name: String,
}

impl FromStr for Topic {
	type Err = UnknownTopicName;

	fn from_str(name: &str) -> Result<Self, Self::Err> {
		let session_after = |prefix| {
			return name
				.strip_prefix(prefix)
				.filter(|identifier| !identifier.is_empty())
				.map(SessionIdentifier::new);
		};

		return match name {
			INDEX_TOPIC => Ok(Self::Index),
			AGENTS_TOPIC => Ok(Self::Agents),
			PROJECTS_TOPIC => Ok(Self::Projects),
			SETTINGS_TOPIC => Ok(Self::Settings),
			VIEWS_TOPIC => Ok(Self::Views),
			_ => session_after(SESSION_TOPIC_PREFIX)
				.map(Self::Session)
				.or_else(|| session_after(STARTED_TOPIC_PREFIX).map(Self::Started))
				.or_else(|| changes_after_prefix(name).map(Self::Changes))
				.ok_or_else(|| UnknownTopicName { name: name.to_owned() }),
		};
	}
}

/// Which changes the topic `name` has, when it is one of them.
fn changes_after_prefix(name: &str) -> Option<ChangesParameters> {
	let (plugin, rest) = name.strip_prefix(CHANGES_TOPIC_PREFIX)?.split_once('/')?;
	let (comparison, session) = rest.split_once('/')?;

	if [plugin, comparison, session].iter().any(|part| return part.is_empty()) {
		return None;
	}

	return Some(ChangesParameters {
		plugin: PluginIdentifier::new(plugin),
		session: SessionIdentifier::new(session),
		comparison: Comparison::from(comparison.to_owned()),
	});
}
