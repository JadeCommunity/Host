use crate::AgentIdentifier;
use crate::ConfigurationOptionChoice;
use crate::ImageSupport;
use crate::PluginIdentifier;
use crate::open::open_enum;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

open_enum! {
	/// Whether an agent can run sessions on the host (D-0044, D-0080, T-0013).
	pub enum AgentState {
		/// The agent's program is on the host's path, and nothing stops it from
		/// running sessions.
		Installed = "installed",

		/// The agent's program is not on the host's path.
		Missing = "missing",

		/// The agent needs the person to sign in to it, on the host, with the
		/// agent itself.
		SignInRequired = "signInRequired",

		/// The plugin does not support the installed version of the agent, so
		/// the agent starts no session until it is updated.
		VersionUnsupported = "versionUnsupported",

		/// The person turned the plugin of the agent off, so the agent starts no
		/// session and the host does not look for its program (T-0246).
		PluginOff = "pluginOff",
	}
}

/// An icon as an SVG document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SvgIcon {
	/// The text of the SVG document.
	pub document: String,
}

open_union! {
	/// The icon of an agent, which its plugin's manifest declares (D-0044).
	#[derive(Eq)]
	pub enum Icon(tag = "type") {
		/// An SVG document.
		Svg(SvgIcon) = "svg",
	}
}

/// An agent that a plugin declares (D-0044).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
	pub identifier: AgentIdentifier,

	/// The name of the agent, for the person.
	pub name: String,

	/// The plugin that declares the agent.
	pub plugin: PluginIdentifier,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<Icon>,

	pub state: AgentState,

	/// The version of the agent's program, when it is installed and the plugin
	/// read it (D-0080).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub version: Option<String>,

	/// What the person can do about the state: the install hint of a missing
	/// agent, or the hint the plugin gives for a sign-in or an update.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub hint: Option<String>,

	/// The folders of the path the host searched, for a missing agent.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub searched_path: Vec<String>,

	/// The models that the agent offers, in its order. Empty until the host
	/// has listed them, which it does after it detects an installed agent
	/// (D-0101, T-0078).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub models: Vec<AgentModel>,

	/// The permission modes that a session of the agent can start in, in its
	/// order: values that the configuration option of category `mode` of a
	/// session takes. They come with the models, and stay empty for an agent
	/// that has no modes (D-0142, T-0152).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub modes: Vec<ConfigurationOptionChoice>,

	/// The value, among `modes`, of the mode that the agent starts a session in
	/// when the person picks none, outside of any project: the settings of a
	/// project can name another. Nothing when the agent does not say.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_mode: Option<String>,
}

/// What an agent offers for a new session, as the driver of its plugin tells
/// the host (`driver.on-listing-output` in `wit/host.wit`). A client gets the
/// members in [`Agent`], which documents them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentOffer {
	pub models: Vec<AgentModel>,

	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub modes: Vec<ConfigurationOptionChoice>,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_mode: Option<String>,
}

/// A model that an agent offers, before any session exists (D-0101).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
	/// The model as the agent knows it: the value that the configuration
	/// option of category `model` of a session of the agent takes for it.
	pub value: String,

	/// The name of the model, for the person.
	pub name: String,

	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,

	/// How much the model can reason, in the agent's order: the values that the
	/// configuration option of category `thinkingLevel` of a session takes for
	/// this model. Empty when the agent offers no choice.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub efforts: Vec<ConfigurationOptionChoice>,

	/// The value, among `efforts`, of the effort that the agent gives a
	/// session of this model when the person picks none: the default that the
	/// person set in the agent, or else the agent's own (T-0088). Nothing when
	/// the agent does not say, or when its default is not one of `efforts`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_effort: Option<String>,

	/// The images that a prompt can carry on this model. Left out when the model
	/// takes none, or when the agent does not say (T-0022).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub images: Option<ImageSupport>,
}
