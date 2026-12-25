use super::tools::ToolAnswer;
use super::tools::Tools;
use jade_protocol::error_code;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

/// The versions of the protocol that this server speaks, the newest first. What it
/// uses is the same in all of them.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// A message of the agent. One without an identifier is a notification, and one
/// without a method answers something that this server never asks.
#[derive(Deserialize)]
struct Incoming {
	#[serde(rename = "id")]
	identifier: Option<Value>,

	method: Option<String>,

	#[serde(default, rename = "params")]
	parameters: Value,
}

/// The parameters of `tools/call`.
#[derive(Deserialize)]
struct ToolCall {
	name: String,

	#[serde(default)]
	arguments: Value,
}

/// An error of JSON-RPC, for a message that the server cannot take. A tool that
/// fails answers with a result that says so, which the agent reads.
struct Failure {
	code: i64,
	message: String,
}

/// The server at the other end of the standard input of an agent.
pub(super) struct Server {
	tools: Tools,
}

impl Server {
	pub(super) const fn new(tools: Tools) -> Self {
		return Self { tools };
	}

	/// The answer to one line of the agent, or nothing for a message that wants
	/// none.
	pub(super) async fn answer(&mut self, line: &str) -> Option<Value> {
		let Ok(Incoming { identifier, method, parameters }) = serde_json::from_str(line) else {
			return Some(failure(
				&Value::Null,
				&Failure { code: error_code::PARSE_ERROR, message: "the line is no message of JSON-RPC".to_owned() },
			));
		};

		let (identifier, method) = identifier.zip(method)?;

		return Some(match self.handle(&method, parameters).await {
			Ok(result) => json!({ "jsonrpc": "2.0", "id": identifier, "result": result }),
			Err(error) => failure(&identifier, &error),
		});
	}

	async fn handle(&mut self, method: &str, parameters: Value) -> Result<Value, Failure> {
		return match method {
			"initialize" => Ok(self.introduce(&parameters)),
			"ping" => Ok(json!({})),
			"tools/list" => Ok(json!({ "tools": self.tools.describe() })),
			"tools/call" => {
				let call: ToolCall = serde_json::from_value(parameters)
					.map_err(|error| return Failure { code: error_code::INVALID_PARAMS, message: error.to_string() })?;

				let Some(answer) = self.tools.call(&call.name, call.arguments).await else {
					let message = format!("there is no tool {}", call.name);

					return Err(Failure { code: error_code::INVALID_PARAMS, message });
				};

				Ok(result_of(answer))
			}
			_ => Err(Failure { code: error_code::METHOD_NOT_FOUND, message: format!("this server has no {method}") }),
		};
	}

	/// The answer to `initialize`: the version that the agent asked for when this
	/// server speaks it, and the newest one otherwise.
	fn introduce(&self, parameters: &Value) -> Value {
		let asked = parameters["protocolVersion"].as_str();
		let version = VERSIONS
			.into_iter()
			.find(|version| return asked == Some(version))
			.unwrap_or(VERSIONS[0]);

		return json!({
			"protocolVersion": version,
			"capabilities": { "tools": {} },
			"serverInfo": { "name": "jade", "version": env!("CARGO_PKG_VERSION") },
			"instructions": self.tools.instructions(),
		});
	}
}

fn failure(identifier: &Value, error: &Failure) -> Value {
	return json!({ "jsonrpc": "2.0", "id": identifier, "error": { "code": error.code, "message": error.message } });
}

/// The result of a tool: a text for the model, and the values for a script that
/// called it.
fn result_of(answer: Result<ToolAnswer, String>) -> Value {
	return match answer {
		Ok(ToolAnswer { text, values }) => {
			json!({ "content": [{ "type": "text", "text": text }], "structuredContent": values })
		}
		Err(problem) => json!({ "content": [{ "type": "text", "text": problem }], "isError": true }),
	};
}
