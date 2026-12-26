use crate::SessionIdentifier;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::fmt;

/// The smallest amount that two digits after the point show.
const SMALLEST_SHOWN: f64 = 0.01;

/// An amount of money.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
	pub amount: f64,

	/// The code of the currency, as in ISO 4217, such as `USD`.
	pub currency: String,
}

// The amount is a number of JSON, which has no value that differs from itself.
impl Eq for Cost {}

/// Such as `$4.10`, `less than $0.01` or `4.10 EUR`, as an agent reads it.
impl fmt::Display for Cost {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let is_tiny = self.amount > 0.0 && self.amount < SMALLEST_SHOWN;
		let amount = if is_tiny { SMALLEST_SHOWN } else { self.amount };

		if is_tiny {
			formatter.write_str("less than ")?;
		}

		if self.currency == "USD" {
			return write!(formatter, "${amount:.2}");
		}

		return write!(formatter, "{amount:.2} {}", self.currency);
	}
}

open_enum! {
	/// What a part of the context of a session holds (T-0176).
	pub enum ContextPartKind {
		/// The prompt of the system, without what has a kind of its own.
		SystemPrompt = "systemPrompt",

		/// The tools that the agent has without an MCP server.
		SystemTools = "systemTools",

		/// The tools of MCP servers.
		McpTools = "mcpTools",

		/// The files with instructions for the agent, such as `AGENTS.md` and
		/// `CLAUDE.md`, with those that the person has for every project.
		ProjectInstructions = "projectInstructions",

		/// The list of skills that the agent can load.
		Skills = "skills",

		/// What the person and the agent wrote, with the thoughts of the agent.
		Messages = "messages",

		/// The tool calls and what the tools gave.
		ToolUses = "toolUses",

		/// Anything else, which the name of the part says.
		Other = "other",
	}
}

/// A part of what the context of a session holds (T-0176).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContextPart {
	pub kind: ContextPartKind,

	/// The name of the part, for the person, in the words of the agent. A part
	/// of the kind `other` has one, and so does a part of a kind that a later
	/// version adds, so that a client can show a part whose kind it does not
	/// know.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,

	pub tokens: u64,

	/// Whether the tokens are an estimate, because the agent does not count this
	/// part. Left out when it is false.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub estimated: bool,
}

/// What a session used, as far as the agent reports it (D-0040). Each field is
/// left out when the agent does not report it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
	/// The tokens that the context of the session holds.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub used_tokens: Option<u64>,

	/// The tokens that the context of the model holds at most.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub context_window: Option<u64>,

	/// What the session cost so far.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cost: Option<Cost>,

	/// What the tokens of `used_tokens` are, in the order of the driver. Their
	/// tokens add up to it, and each kind besides `other` comes at most once.
	/// Empty when the agent does not say it, or not yet (T-0176).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub parts: Vec<ContextPart>,
}

/// The update of kind `session/usage`: replaces the usage of the session
/// whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UsageUpdate {
	pub session: SessionIdentifier,
	pub usage: Usage,
}
