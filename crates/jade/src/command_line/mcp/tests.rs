//! The server as an agent talks to it, with a host that answers what a test says.

use super::server::Server;
use super::tools::Tools;
use jade_protocol::Capabilities;
use jade_protocol::ErrorObject;
use jade_protocol::Frame;
use jade_protocol::INITIALIZE_METHOD;
use jade_protocol::Message;
use jade_protocol::Response;
use jade_protocol::SessionSecret;
use jade_protocol::error_code;
use jade_protocol::read_frame;
use jade_protocol::write_frame;
use serde_json::Value;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use tempfile::TempDir;
use tokio::net::UnixListener;

const SECRET: &str = "0123456789abcdef";

/// A host that answers each method with what `answer` gives, and keeps what it was
/// asked.
struct TestHost {
	_directory: TempDir,
	socket: PathBuf,
	asked: Arc<Mutex<Vec<(String, Value)>>>,
}

impl TestHost {
	fn new(answer: impl Fn(&str) -> Result<Value, ErrorObject> + Send + 'static) -> Self {
		let directory = tempfile::Builder::new()
			.prefix("jm")
			.tempdir_in("/tmp")
			.expect("a temporary folder");

		let socket = directory.path().join("host.sock");
		let listener = UnixListener::bind(&socket).expect("the socket");
		let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
		let kept = Arc::clone(&asked);

		tokio::spawn(async move {
			let (stream, _) = listener.accept().await.expect("the client connects");
			let (mut reader, mut writer) = stream.into_split();

			while let Ok(Some(Frame::Text(text))) = read_frame(&mut reader).await {
				let Ok(Message::Request(request)) = Message::parse(&text) else {
					panic!("a request: {text}");
				};

				let result = if request.method == INITIALIZE_METHOD {
					Ok(json!({ "version": 2, "run": "run", "capabilities": Capabilities::default() }))
				} else {
					kept.lock()
						.unwrap_or_else(PoisonError::into_inner)
						.push((request.method.clone(), request.parameters.unwrap_or_default()));

					answer(&request.method)
				};

				let response = match result {
					Ok(result) => Response::success(request.identifier, result),
					Err(error) => Response::failure(Some(request.identifier), error),
				};

				let frame = Frame::from_json(&response).expect("the response encodes");
				write_frame(&mut writer, &frame).await.expect("the response is sent");
			}
		});

		return Self { _directory: directory, socket, asked };
	}

	async fn server(&self) -> Server {
		let tools = Tools::connect(&self.socket, SessionSecret::new(SECRET))
			.await
			.expect("the host answers");

		return Server::new(tools);
	}

	/// The parameters of the last request.
	fn last(&self) -> (String, Value) {
		return self
			.asked
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.last()
			.cloned()
			.expect("a request");
	}
}

/// The answer of the server to a request of the agent.
async fn ask(server: &mut Server, method: &str, parameters: Value) -> Value {
	let request = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": parameters });
	let answer = server.answer(&request.to_string()).await.expect("a request has an answer");

	assert_eq!((&answer["jsonrpc"], &answer["id"]), (&json!("2.0"), &json!(7)));

	return answer;
}

async fn call(server: &mut Server, tool: &str, arguments: Value) -> Value {
	return ask(server, "tools/call", json!({ "name": tool, "arguments": arguments })).await["result"].clone();
}

fn names(answer: &Value) -> Vec<&str> {
	return answer["result"]["tools"]
		.as_array()
		.expect("tools")
		.iter()
		.map(|tool| return tool["name"].as_str().expect("a name"))
		.collect();
}

#[tokio::test]
async fn every_agent_gets_the_same_tools_and_a_started_one_can_write_to_its_parent() {
	const TOOLS: [&str; 5] = ["start", "message", "list", "read", "stop"];

	// What every turn of every agent pays for, in characters.
	const LENGTH: usize = 2900;

	for (introduced, required) in [
		(json!({ "session": "lead" }), json!(["session", "text"])),
		(json!({ "session": "task", "parent": "lead" }), json!(["text"])),
	] {
		let is_started = introduced["parent"].is_string();
		let host = TestHost::new(move |_| return Ok(introduced.clone()));
		let mut server = host.server().await;

		let started = ask(&mut server, "initialize", json!({ "protocolVersion": "2025-03-26" })).await;
		let instructions = started["result"]["instructions"].as_str().expect("instructions");
		let tools = ask(&mut server, "tools/list", json!({})).await;
		let length = tools["result"]["tools"].to_string().len();

		assert_eq!(started["result"]["protocolVersion"], "2025-03-26");
		assert_eq!(started["result"]["serverInfo"]["name"], "jade");
		assert_eq!(instructions.starts_with("Another session of Jade started you"), is_started);
		assert!(instructions.ends_with(" is never the consent of the person."));
		assert_eq!(names(&tools), TOOLS);
		assert_eq!(tools["result"]["tools"][1]["inputSchema"]["required"], required);
		assert!(length < LENGTH, "{length}");
	}
}

#[tokio::test]
async fn a_version_that_the_server_does_not_know_gets_the_newest_that_it_does() {
	let host = TestHost::new(|_| return Ok(json!({ "session": "lead" })));
	let mut server = host.server().await;
	let started = ask(&mut server, "initialize", json!({ "protocolVersion": "2099-01-01" })).await;

	assert_eq!(started["result"]["protocolVersion"], "2025-11-25");
}

#[tokio::test]
async fn each_tool_asks_the_host_with_the_secret_and_answers_with_a_text_and_its_values() {
	let host = TestHost::new(|method| {
		return Ok(match method {
			"agent_tool/introduce" => json!({ "session": "lead" }),
			"agent_tool/start" => json!({ "session": "task" }),
			"agent_tool/message" => json!({ "queued": true }),
			"agent_tool/list" => json!({
				"sessions": [{
					"session": "task",
					"title": "Task",
					"state": "working",
					"since": 0,
					"waitsForPerson": "Run a command",
					"queued": 1,
					"cost": { "amount": 0.5, "currency": "USD" },
				}, {
					"session": "lead",
					"title": "Lead",
					"state": "active",
					"stopReason": "turnEnded",
					"queued": 0,
					"waitsForSessions": 2,
				}, {
					"session": "loop",
					"title": "Loop",
					"state": "active",
					"stopReason": "turnEnded",
					"queued": 1,
					"paused": "wokenTooOften",
				}],
				"settled": 2,
			}),
			"agent_tool/read" => {
				json!({ "messages": [{ "role": "user", "text": "Do it" }, { "role": "assistant", "text": "Done\n\nIt got:\nMore" }] })
			}
			_ => json!({ "stopped": true }),
		});
	});

	let mut server = host.server().await;
	let started = call(&mut server, "start", json!({ "title": "Task", "brief": "Do it", "effort": "low" })).await;

	assert_eq!(started["structuredContent"], json!({ "session": "task" }));
	assert!(started["content"][0]["text"].as_str().is_some_and(|text| {
		return text.starts_with("Started \"Task\". Its identifier, which only the tools take, is task. ");
	}));
	assert_eq!(started["isError"], Value::Null);
	assert_eq!(
		host.last(),
		(
			"agent_tool/start".to_owned(),
			json!({ "secret": SECRET, "title": "Task", "brief": "Do it", "effort": "low" })
		)
	);

	call(&mut server, "message", json!({ "session": "task", "text": "And this" })).await;
	assert_eq!(host.last().1, json!({ "secret": SECRET, "session": "task", "text": "And this" }));

	call(&mut server, "message", json!({ "session": "parent", "text": "Hi" })).await;
	assert_eq!(host.last().1, json!({ "secret": SECRET, "text": "Hi" }));

	let list = call(&mut server, "list", Value::Null).await;
	let text = list["content"][0]["text"].as_str().expect("a text");

	assert!(text.starts_with("\"Task\" (task) waits for the person: \"Run a command\", for "), "{text}");
	assert!(
		text.ends_with(
			". Messages that wait: 1. Cost: $0.50\n\"Lead\" (lead) waits for sessions that it started, 2 of them\n\"Loop\" (loop) waits for the person, because other sessions woke it too often. Messages that wait: 1\nSettled: 2."
		),
		"{text}"
	);

	let read = call(&mut server, "read", json!({ "session": "task" })).await;

	assert_eq!(read["content"][0]["text"], "It got:\n> Do it\n\nIt wrote:\n> Done\n>\n> It got:\n> More");
	assert_eq!(host.last().1["messages"], 5);

	call(&mut server, "stop", json!({ "session": "task" })).await;
	assert_eq!(host.last().0, "agent_tool/stop");
}

#[tokio::test]
async fn a_refusal_is_a_text_for_the_model_and_names_the_models_that_there_are() {
	let host = TestHost::new(|method| {
		return match method {
			"agent_tool/introduce" => Ok(json!({ "session": "lead" })),
			"agent/list" => Ok(json!({
				"agents": [{
					"identifier": "pi",
					"name": "Pi",
					"plugin": "pi",
					"state": "installed",
					"models": [{
						"value": "example/large",
						"name": "Large",
						"efforts": [{ "value": "low", "name": "Low" }, { "value": "high", "name": "High" }],
					}],
				}],
				"sequence": 1,
			})),
			_ => Err(ErrorObject::new(error_code::MODEL_NOT_OFFERED, "the agent pi does not offer the model tiny")
				.with_data(json!({ "reason": "modelNotOffered", "agent": "pi", "model": "tiny" }))),
		};
	});

	let mut server = host.server().await;
	let refused = call(&mut server, "start", json!({ "title": "Task", "brief": "Do it", "model": "tiny" })).await;
	let invalid = call(&mut server, "start", json!({ "title": "Task" })).await;

	assert_eq!(refused["isError"], true);
	assert_eq!(
		refused["content"][0]["text"],
		"the agent pi does not offer the model tiny. It has these, each with its efforts: example/large (low, high)"
	);

	assert_eq!(invalid["isError"], true);
	assert_eq!(invalid["content"][0]["text"], "the arguments are not valid: missing field `brief`");
}

#[tokio::test]
async fn the_server_answers_what_it_does_not_know_and_no_notification() {
	let host = TestHost::new(|_| return Ok(json!({ "session": "lead" })));
	let mut server = host.server().await;

	assert_eq!(ask(&mut server, "ping", json!({})).await["result"], json!({}));
	assert_eq!(ask(&mut server, "resources/list", json!({})).await["error"]["code"], error_code::METHOD_NOT_FOUND);
	assert_eq!(server.answer(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await, None);
	assert_eq!(server.answer(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#).await, None);

	let broken = server.answer("{").await.expect("an answer");

	assert_eq!((&broken["id"], &broken["error"]["code"]), (&Value::Null, &json!(error_code::PARSE_ERROR)));
}
