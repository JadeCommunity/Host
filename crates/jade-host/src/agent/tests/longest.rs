//! The longest prompt and the longest line of an agent, through a plugin in
//! JavaScript with the memory that the host gives it (T-0022).
//!
//! Each text has an emoji, because the engine then keeps the whole text at two
//! bytes for each character.

use super::pictures::image;
use super::pictures::png;
use super::pictures::text;
use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::script::texts_of;
use super::support::Fixture;
use crate::agent::process::OUTPUT_LINE_BYTES;
use jade_protocol::MAXIMUM_PROMPT_LENGTH;
use jade_protocol::PromptContent;
use jade_protocol::Update;
use jade_protocol::prompt_length;
use serde_json::Value;
use serde_json::json;

/// A driver that translates as the SDK of Jade does. Its replies say how long a
/// line of the agent was.
const SERVER: &str = "
	const status = { version: '1.0.0', signIn: { tag: 'unknown' }, support: { tag: 'supported' } };
	const encoder = new TextEncoder();

	export const agents = { detect: () => status };

	export const driver = {
		start: ({ session }) => {
			const choices = [{ value: 'large', name: 'Large', images: { mediaTypes: ['image/png'] } }];
			const control = { type: 'select', currentValue: 'large', choices };
			const configurationOptions = [{ identifier: 'model', name: 'Model', category: 'model', control }];
			const update = { kind: 'session/configurationOptions', session, configurationOptions };
			return { arguments: [], environment: [], actions: [{ tag: 'emit', val: JSON.stringify(update) }] };
		},
		onOutput: (session, line) => {
			const { type, text } = JSON.parse(line);
			if (type === 'done') return [{ tag: 'end-turn', val: JSON.stringify('turnEnded') }];

			const content = [{ type: 'text', text: String(text.length) }];
			const update = { kind: 'session/message', session, message: 'reply-0', role: 'assistant', content };
			return [{ tag: 'emit', val: JSON.stringify(update) }];
		},
		onCommand: (session, command) => {
			const blocks = JSON.parse(command.val);
			const message = blocks.filter(({ type }) => type === 'text').map(({ text }) => text).join();
			const images = blocks.filter(({ type }) => type === 'image').map(({ data }) => ({ type: 'image', data }));
			return [{ tag: 'write', val: encoder.encode(`${JSON.stringify({ type: 'prompt', message, images })}\n`) }];
		},
		onExit: () => [],
		listModels: () => ({ arguments: [], environment: [], input: new Uint8Array() }),
		onListingOutput: () => undefined,
	};
";

/// Sends `prompt` in a new session of `SERVER`, whose agent follows `script`, and
/// returns the length that the driver counted in the line of the agent.
async fn length_of_the_reply(script: &Value, prompt: &[Value]) -> usize {
	let fixture = Fixture::with_server(script, SERVER);
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client
		.updates_until(|update| return matches!(update, Update::SessionConfigurationOptions(_)))
		.await;

	client
		.call("session/prompt", &json!({ "session": session, "prompt": prompt }))
		.await
		.expect("the host takes the prompt");

	let updates = client.updates_until(ends_turn).await;
	let error = fixture.sessions.session(&session).expect("the session exists").error;

	assert_eq!(error, None);

	return texts_of(&updates, "reply-0")
		.pop()
		.expect("the driver read the line of the agent")
		.parse()
		.expect("the reply is a length");
}

#[tokio::test]
async fn the_longest_prompt_reaches_the_agent_and_comes_back() {
	let half = image("image/png", &png(1, 1, MAXIMUM_PROMPT_LENGTH * 3 / 4 / 2 - 100));
	let mut prompt = vec![half.clone(), half, text("😀")];

	let length = |prompt: &[Value]| {
		let blocks: Vec<PromptContent> = serde_json::from_value(json!(prompt)).expect("the blocks decode");

		return prompt_length(&blocks);
	};

	let room = MAXIMUM_PROMPT_LENGTH - length(&prompt);
	prompt.pop();
	prompt.push(text(&format!("😀{}", "a".repeat(room))));

	assert_eq!(length(&prompt), MAXIMUM_PROMPT_LENGTH);

	let echoed = length_of_the_reply(&json!({ "prompt": ["echo", done("turnEnded")] }), &prompt).await;

	assert!(echoed > MAXIMUM_PROMPT_LENGTH - 200, "{echoed}");
}

#[tokio::test]
async fn the_longest_line_of_an_agent_fits_in_its_plugin() {
	let line = |length: usize| return json!({ "type": "text", "text": format!("😀{}", "a".repeat(length)) });
	let length = OUTPUT_LINE_BYTES - line(0).to_string().len();
	let script = json!({ "prompt": [print(&line(length)), done("turnEnded")] });

	// An emoji has two characters in JavaScript.
	assert_eq!(length_of_the_reply(&script, &[text("Hi")]).await, length + 2);
}

#[tokio::test]
async fn a_session_goes_on_without_a_line_that_is_too_long_for_its_plugin() {
	let too_long = json!({ "type": "text", "text": "a".repeat(OUTPUT_LINE_BYTES) });
	let next = json!({ "type": "text", "text": "next" });
	let script = json!({ "prompt": [print(&too_long), print(&next), done("turnEnded")] });

	assert_eq!(length_of_the_reply(&script, &[text("Hi")]).await, 4);
}
