//! Sessions whose plugin is a `server.js` in the runner (T-0099).

use super::script::ends_turn;
use super::script::error_of;
use super::script::texts_of;
use super::support::Fixture;
use serde_json::Value;
use serde_json::json;

/// A driver for the scripted agent. It answers after a timer, and throws at
/// the line of a prompt that says `throw`.
const SERVER: &str = "
	const status = { version: '1.0.0', signIn: { tag: 'unknown' }, support: { tag: 'supported' } };
	const wait = () => new Promise((resolve) => setTimeout(resolve, 5));
	const turns = new Map();

	export const agents = { detect: () => status };

	export const driver = {
		start: ({ session }) => {
			turns.set(session, 0);
			return { arguments: [], environment: [], actions: [] };
		},
		onOutput: async (session, line) => {
			await wait();
			const { text } = JSON.parse(line);
			if (text.includes('throw')) throw new TypeError('not a reply');

			const turn = turns.get(session);
			turns.set(session, turn + 1);
			const content = [{ type: 'text', text: JSON.parse(text).text }];
			const message = { kind: 'session/message', session, message: `reply-${turn}`, role: 'assistant', content };
			return [{ tag: 'emit', val: JSON.stringify(message) }, { tag: 'end-turn', val: JSON.stringify('turnEnded') }];
		},
		onCommand: (session, command) => {
			if (command.tag !== 'prompt') return [];
			const line = JSON.stringify({ type: 'prompt', text: JSON.parse(command.val)[0].text });
			return [{ tag: 'write', val: new TextEncoder().encode(line + '\\n') }];
		},
		onExit: (session) => {
			turns.delete(session);
			return [];
		},
		listModels: () => ({ arguments: [], environment: [], input: new Uint8Array() }),
		onListingOutput: () => undefined,
	};
";

/// An agent that answers each prompt with the line it read.
fn script() -> Value {
	return json!({ "prompt": ["echo"] });
}

#[tokio::test]
async fn server_drives_a_session() {
	let fixture = Fixture::with_server(&script(), SERVER);
	let mut client = fixture.client().await;
	let session = client.create("first").await;

	client.prompt(&session.identifier, "Hello").await.expect("the prompt is sent");

	let updates = client.updates_until(ends_turn).await;

	assert_eq!(texts_of(&updates, "reply-0"), ["Hello"]);
	assert!(!updates.iter().any(|update| return error_of(update).is_some()));
}

#[tokio::test]
async fn server_that_throws_ends_only_the_session_of_the_call() {
	let fixture = Fixture::with_server(&script(), SERVER);
	let mut first_client = fixture.client().await;
	let mut second_client = fixture.client().await;
	let first = first_client.create("first").await;
	let second = second_client.create("second").await;

	first_client
		.prompt(&first.identifier, "throw")
		.await
		.expect("the prompt is sent");

	let updates = first_client.updates_until(|update| return error_of(update).is_some()).await;
	let error = updates.last().and_then(error_of).expect("the session shows an error");

	second_client
		.prompt(&second.identifier, "Hello")
		.await
		.expect("the prompt is sent");

	let updates = second_client.updates_until(ends_turn).await;

	assert_eq!(error.message, "the plugin scripted failed: TypeError: not a reply");
	assert_eq!(texts_of(&updates, "reply-0"), ["Hello"]);
}
