use crate::support::Plugin;

#[tokio::test]
async fn function_answers_with_what_it_returns() {
	let mut plugin = Plugin::detecting("(agent) => `found ${agent}`").await;

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("found pi"));
}

#[tokio::test]
async fn function_answers_with_what_its_promise_gives() {
	let mut plugin = Plugin::detecting("async (agent) => { await null; return `found ${agent}`; }").await;

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("found pi"));
}

#[tokio::test]
async fn plugin_keeps_its_state_between_calls() {
	let mut plugin = Plugin::detecting("(() => { let count = 0; return () => String(++count); })()").await;

	plugin.version("pi").await.expect("the first answer");

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("2"));
}

#[tokio::test]
async fn function_is_a_method_of_its_interface() {
	let source = "
		class Agents {
			#version = '1.2.3';
			detect() { return { version: this.#version, signIn: { tag: 'unknown' }, support: { tag: 'supported' } }; }
		}
		export const agents = new Agents();
	";

	let mut plugin = Plugin::load(source).await.expect("the plugin loads");

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("1.2.3"));
}

#[tokio::test]
async fn answer_that_nothing_can_settle_is_an_error_at_once() {
	let mut plugin = Plugin::detecting("(agent) => agent === 'lost' ? new Promise(() => {}) : 'found'").await;

	let failure = plugin.version("lost").await.expect_err("the promise never settles");

	assert_eq!(
		failure.message,
		"agents.detect never answers: it waits for a promise, and no timer is left that could settle it"
	);
	assert_eq!(plugin.version("pi").await.expect("the next call works").as_deref(), Some("found"));
}
