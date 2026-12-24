use crate::support::Plugin;
use crate::support::bindings::jade::runner::reports::Level;

#[tokio::test]
async fn error_gives_its_message_and_its_place() {
	let source = "
export const agents = {
	detect: (agent) => read(agent),
};

function read(agent) {
	if (agent === 'broken') throw new TypeError('no version');
	return { version: '1.0.0', signIn: { tag: 'unknown' }, support: { tag: 'supported' } };
}
";

	let mut plugin = Plugin::load(source).await.expect("the plugin loads");

	let failure = plugin.version("broken").await.expect_err("the plugin throws");
	let next = plugin.version("pi").await.expect("the next call works");

	assert_eq!(failure.message, "TypeError: no version");
	assert_eq!(failure.stack, "    at read (server.js:7:36)\n    at detect (server.js:3:26)");
	assert_eq!(next.as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn rejected_promise_gives_the_error() {
	let mut plugin = Plugin::detecting("async () => { await null; throw new RangeError('too old'); }").await;

	let failure = plugin.version("pi").await.expect_err("the plugin rejects");

	assert_eq!(failure.message, "RangeError: too old");
	assert!(failure.stack.contains("server.js:1:"), "{}", failure.stack);
	assert_eq!(plugin.host().log, [], "the host has the error, so the log does not repeat it");
}

#[tokio::test]
async fn causes_of_an_error_follow_its_stack() {
	let mut plugin = Plugin::detecting(
		"() => { throw new Error('no status', { cause: new TypeError('no version', { cause: 'the file is empty' }) }); }",
	)
	.await;

	let failure = plugin.version("pi").await.expect_err("the plugin throws");

	let lines: Vec<&str> = failure
		.stack
		.lines()
		.filter(|line| return !line.starts_with("    at "))
		.collect();

	assert_eq!(failure.message, "Error: no status");
	assert_eq!(lines, ["Caused by: TypeError: no version", "Caused by: the file is empty"]);
}

#[tokio::test]
async fn value_that_is_no_error_gives_its_text() {
	let mut plugin = Plugin::detecting("(agent) => { throw agent === 'text' ? 'broken' : { code: 7 }; }").await;

	let text = plugin.version("text").await.expect_err("the plugin throws");
	let object = plugin.version("object").await.expect_err("the plugin throws");

	assert_eq!((text.message.as_str(), text.stack.as_str()), ("broken", ""));
	assert_eq!(object.message, r#"{"code":7}"#);
}

#[tokio::test]
async fn rejection_that_nothing_handles_goes_to_the_log() {
	let mut plugin = Plugin::detecting("() => { Promise.reject(new Error('lost')); return 'found'; }").await;

	let version = plugin.version("pi").await.expect("the call works");
	let [(level, line)] = plugin.host().log.as_slice() else {
		panic!("{:?}", plugin.host().log);
	};

	assert_eq!(version.as_deref(), Some("found"));
	assert_eq!(*level, Level::Error);
	assert!(line.starts_with("Uncaught Error: lost\n    at "), "{line}");
}

#[tokio::test]
async fn error_of_a_microtask_goes_to_the_log() {
	let mut plugin =
		Plugin::detecting("() => { queueMicrotask(() => { throw new Error('lost'); }); return 'found'; }").await;

	let version = plugin.version("pi").await.expect("the call works");

	assert_eq!(version.as_deref(), Some("found"));
	assert!(plugin.host().log[0].1.starts_with("Uncaught Error: lost\n    at "), "{:?}", plugin.host().log);
}

#[tokio::test]
async fn rejection_that_is_handled_in_time_is_not_logged() {
	let mut plugin = Plugin::detecting(
		"async () => { const lost = Promise.reject(new Error('lost')); await null; return lost.catch(() => 'found'); }",
	)
	.await;

	let version = plugin.version("pi").await.expect("the call works");

	assert_eq!(version.as_deref(), Some("found"));
	assert_eq!(plugin.host().log, []);
}

#[tokio::test]
async fn recursion_without_an_end_is_an_error() {
	let mut plugin = Plugin::detecting(
		"(agent) => {
			const recurse = (depth) => recurse(depth + 1) + 1;
			if (agent === 'function') return recurse(0);
			if (agent === 'text') return JSON.parse('['.repeat(1_000_000));
			return 'found';
		}",
	)
	.await;

	for agent in ["function", "text"] {
		let failure = plugin.version(agent).await.expect_err("the stack ends");

		assert_eq!(failure.message, "RangeError: Maximum call stack size exceeded");
	}

	assert_eq!(plugin.version("pi").await.expect("the next call works").as_deref(), Some("found"));
}
