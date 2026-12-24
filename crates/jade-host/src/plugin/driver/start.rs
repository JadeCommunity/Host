use super::action::decode_actions;
use super::command::json;
use crate::configuration::is_valid_variable_name;
use crate::plugin::CallError;
use crate::plugin::DriverAction;
use crate::plugin::bindings::exports::jade::host::driver;
use crate::plugin::bindings::jade::host::settings::Setting;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ModelChoice;
use jade_protocol::Plan;
use jade_protocol::SessionIdentifier;
use std::collections::BTreeMap;

/// A session that starts or resumes, as the host tells the driver of its
/// agent's plugin (`driver.start` in `wit/host.wit`). The host adds the
/// settings of the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStart {
	/// Jade's identifier of the session. It stays the same when the session
	/// resumes.
	pub session: SessionIdentifier,

	/// The agent, as the plugin's manifest declares it.
	pub agent: AgentIdentifier,

	/// The absolute path of the project folder, where the agent's process runs.
	pub folder: String,

	/// The agent's own identifier of the session, for a session that resumes.
	/// Nothing for a new session.
	pub agent_session: Option<AgentSessionIdentifier>,

	/// The plan that the session showed last, with no entries for a new
	/// session (D-0098).
	pub plan: Plan,

	/// The model that the person picked (T-0078). Nothing once the driver gave
	/// the options of the session, whose values the host sets again.
	pub model: Option<ModelChoice>,

	/// The permission mode that the person picked (T-0152), as for `model`.
	pub mode: Option<String>,
}

impl SessionStart {
	pub(in crate::plugin) fn to_interface(&self, settings: Vec<Setting>) -> driver::SessionStart {
		return driver::SessionStart {
			session: self.session.as_str().to_owned(),
			agent: self.agent.as_str().to_owned(),
			folder: self.folder.clone(),
			agent_session: self
				.agent_session
				.as_ref()
				.map(|identifier| return identifier.as_str().to_owned()),
			plan: json(&self.plan),
			model: self.model.as_ref().map(|choice| {
				return driver::ModelChoice { model: choice.model.clone(), effort: choice.effort.clone() };
			}),
			mode: self.mode.clone(),
			settings,
		};
	}
}

/// What the driver returns for a session that starts or resumes: what starts
/// the agent's process, and what to do once it runs.
///
/// The program comes from the manifest (D-0044). The host starts it with the
/// arguments of the manifest, then [`arguments`](Self::arguments), then the
/// arguments that the person sets (D-0085). The variables of the manifest come
/// first, [`environment`](Self::environment) wins over them, and the variables
/// that the person sets win over both.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionLaunch {
	/// The arguments for this session.
	pub arguments: Vec<String>,

	/// The variables for this session.
	pub environment: BTreeMap<String, String>,

	/// The actions to carry out, in order, once the process runs.
	pub actions: Vec<DriverAction>,
}

impl SessionLaunch {
	/// Checks what the driver returned for `session`.
	pub(in crate::plugin) fn decode(
		launch: driver::Launch,
		plugin: &str,
		session: &SessionIdentifier,
	) -> Result<Self, CallError> {
		let environment = decode_environment(launch.environment, plugin)?;
		let actions = decode_actions(launch.actions, plugin, session)?;

		return Ok(Self { arguments: launch.arguments, environment, actions });
	}
}

/// Checks the variables that the plugin `plugin` returned to start its agent.
pub(super) fn decode_environment(
	variables: Vec<driver::Variable>,
	plugin: &str,
) -> Result<BTreeMap<String, String>, CallError> {
	let mut environment = BTreeMap::new();

	for variable in variables {
		if !is_valid_variable_name(&variable.name) {
			return Err(CallError::InvalidLaunch {
				plugin: plugin.to_owned(),
				reason: format!("{:?} cannot be the name of a variable", variable.name),
			});
		}

		environment.insert(variable.name, variable.value);
	}

	return Ok(environment);
}
