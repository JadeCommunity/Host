use super::error::ManifestError;
use crate::configuration::is_valid_variable_name;
use serde::Deserialize;
use std::collections::BTreeMap;

/// An agent that a plugin declares in its manifest, with the fields of D-0044.
///
/// A person changes the program, the arguments and the variables through the
/// standard settings of the plugin (D-0085), not by editing this declaration.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDeclaration {
	/// Stable identifier of the agent.
	pub identifier: String,

	/// Name shown to the person.
	pub name: String,

	/// The program to run. The host searches its PATH when it has no slash.
	pub program: String,

	/// Arguments for the program.
	#[serde(default)]
	pub arguments: Vec<String>,

	/// Environment variables for this agent only.
	#[serde(default)]
	pub environment: BTreeMap<String, String>,

	/// Variable of the agent's configuration folder, such as `CODEX_HOME` (D-0036).
	pub configuration_variable: Option<String>,

	/// Icon of the agent.
	pub icon: Option<String>,

	/// Shown when the program is missing.
	pub install_hint: Option<String>,

	/// Whether the agent gets the variables that `jade mcp` needs, with which it
	/// starts other sessions (D-0160). They have a secret, so only a plugin asks for
	/// them that keeps them from the commands that its agent runs.
	#[serde(default)]
	pub session_tools: bool,
}

impl AgentDeclaration {
	pub(super) fn validate(&self, index: usize) -> Result<(), ManifestError> {
		let required = [("identifier", &self.identifier), ("name", &self.name), ("program", &self.program)];

		for (field, value) in required {
			if value.trim().is_empty() {
				return Err(ManifestError::invalid(format!("agents[{index}].{field}"), "the value cannot be empty"));
			}
		}

		for name in self.environment.keys() {
			validate_variable_name(&format!("agents[{index}].environment.{name}"), name)?;
		}

		if let Some(variable) = &self.configuration_variable {
			validate_variable_name(&format!("agents[{index}].configuration_variable"), variable)?;
		}

		return Ok(());
	}
}

fn validate_variable_name(key: &str, name: &str) -> Result<(), ManifestError> {
	if !is_valid_variable_name(name) {
		return Err(ManifestError::invalid(key, "a variable name cannot be empty or contain '=' or a null character"));
	}

	return Ok(());
}
