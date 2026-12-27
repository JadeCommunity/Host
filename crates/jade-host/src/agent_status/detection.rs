use crate::environment::HostEnvironment;
use crate::plugin::AgentDeclaration;
use crate::plugin::AgentStatus;
use crate::plugin::Availability;
use crate::plugin::Plugin;
use crate::plugin::SignIn;
use crate::plugin::VersionSupport;
use jade_protocol::Agent;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentState;
use jade_protocol::Icon;
use jade_protocol::PluginIdentifier;
use jade_protocol::SvgIcon;

/// Works out the status of one agent of `plugin`. Nothing of one that is off runs, and
/// the host does not look for its programs.
///
/// The host looks for the agent's program on its PATH first (D-0043). A missing
/// program gets the install hint of the manifest and the folders that were
/// searched, and the plugin is not asked. Otherwise the plugin's detection
/// gives the version, the sign-in state and whether it supports the version.
///
/// An unsupported version wins over a sign-in state, because the plugin cannot
/// vouch for what an agent it does not support says about itself.
///
/// A plugin without code, or whose detection fails, leaves the agent
/// installed with no version: the program is there, and nothing says
/// otherwise. A plugin that fails shows when a session starts, and in the log
/// of the plugins.
pub(super) async fn detect_agent(
	plugin: &Plugin,
	declaration: &AgentDeclaration,
	environment: &HostEnvironment,
) -> Agent {
	let mut agent = describe(plugin, declaration);

	if !plugin.is_on() {
		show_off(&mut agent);

		return agent;
	}

	let availability = plugin
		.launch(&declaration.identifier)
		.map(|launch| return launch.availability(environment));

	if let Some(Availability::Missing { searched }) = availability {
		agent.state = AgentState::Missing;
		agent.hint.clone_from(&declaration.install_hint);
		agent.searched_path = searched.iter().map(|folder| return folder.display().to_string()).collect();

		return agent;
	}

	if let Ok(status) = plugin.detect(&declaration.identifier).await {
		apply(&mut agent, status);
	}

	return agent;
}

/// An agent that is installed, from what its manifest says.
pub(super) fn describe(plugin: &Plugin, declaration: &AgentDeclaration) -> Agent {
	let icon = plugin
		.agent_icon(&declaration.identifier)
		.map(|document| return Icon::Svg(SvgIcon { document: document.to_owned() }));

	return Agent {
		identifier: AgentIdentifier::new(declaration.identifier.as_str()),
		name: declaration.name.clone(),
		plugin: PluginIdentifier::new(plugin.manifest().identifier.as_str()),
		icon,
		state: AgentState::Installed,
		version: None,
		hint: None,
		searched_path: Vec::new(),
		models: Vec::new(),
		modes: Vec::new(),
		default_mode: None,
	};
}

/// Shows `agent` as one whose plugin is off, of which nothing else is known.
pub(super) fn show_off(agent: &mut Agent) {
	agent.state = AgentState::PluginOff;
	agent.version = None;
	agent.hint = None;
	agent.searched_path.clear();
}

fn apply(agent: &mut Agent, status: AgentStatus) {
	agent.version = status.version;

	if let VersionSupport::Unsupported(hint) = status.support {
		agent.state = AgentState::VersionUnsupported;
		agent.hint = Some(hint);

		return;
	}

	if let SignIn::Required(hint) = status.sign_in {
		agent.state = AgentState::SignInRequired;
		agent.hint = Some(hint);
	}
}
