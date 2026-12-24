use crate::support::Plugin;
use crate::support::bindings::jade::runner::reports::Level;

/// What a plugin that runs `statement` logs.
async fn logged(statement: &str) -> Vec<(Level, String)> {
	let mut plugin = Plugin::detecting(&format!("() => {{ {statement} }}")).await;

	plugin.version("pi").await.expect("the call works");

	return plugin.host().log.clone();
}

#[tokio::test]
async fn functions_of_the_console_write_with_their_level() {
	let lines = logged(
		"console.debug('one'); console.log('two'); console.info('three'); console.warn('four'); console.error('five');",
	)
	.await;

	let expected = [
		(Level::Debug, "one".to_owned()),
		(Level::Information, "two".to_owned()),
		(Level::Information, "three".to_owned()),
		(Level::Warning, "four".to_owned()),
		(Level::Error, "five".to_owned()),
	];

	assert_eq!(lines, expected);
}

#[tokio::test]
async fn values_are_joined_and_objects_are_json() {
	let lines =
		logged("console.log('found', 2, true, undefined, null, 5n, Symbol('s'), { name: 'pi', list: [1] });").await;

	assert_eq!(lines[0].1, r#"found 2 true undefined null 5 Symbol(s) {"name":"pi","list":[1]}"#);
}

#[tokio::test]
async fn object_that_has_no_json_does_not_fail_the_call() {
	let lines = logged("const loop = {}; loop.loop = loop; console.log(loop); console.log({ size: 1n });").await;

	assert_eq!([lines[0].1.as_str(), lines[1].1.as_str()], ["[object Object]", "[object Object]"]);
}

#[tokio::test]
async fn error_is_logged_with_its_stack() {
	let lines = logged("console.error('failed:', new TypeError('no version'));").await;

	assert!(lines[0].1.starts_with("failed: TypeError: no version\n    at "), "{}", lines[0].1);
}
