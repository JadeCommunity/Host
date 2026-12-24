use crate::support::Plugin;

const AGENTS: &str = "export const agents = { detect: () => {} };";

#[tokio::test]
async fn syntax_error_gives_its_message_and_its_line() {
	let source = "const name = 'pi';\n\nexport const agents = { detect( };\n";

	let failure = Plugin::load(source).await.err().expect("the source does not parse");

	assert!(failure.message.starts_with("SyntaxError: "), "{}", failure.message);
	assert!(failure.stack.contains("server.js:3:"), "{}", failure.stack);
}

#[tokio::test]
async fn error_while_loading_gives_its_message_and_its_line() {
	let source = format!("{AGENTS}\nthrow new Error('no configuration');\n");

	let failure = Plugin::load(&source).await.err().expect("the source throws");

	assert_eq!(failure.message, "Error: no configuration");
	assert!(failure.stack.contains("server.js:2:"), "{}", failure.stack);
}

#[tokio::test]
async fn source_can_wait_while_it_loads() {
	let source = "
		const version = await new Promise((resolve) => setTimeout(() => resolve('1.0.0'), 5));
		export const agents = { detect: () => ({ version, signIn: { tag: 'unknown' }, support: { tag: 'supported' } }) };
	";
	let mut plugin = Plugin::load(source).await.expect("the plugin loads");

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn source_without_the_agents_does_not_load() {
	let nothing = Plugin::load("export const name = 'pi';").await.err().expect("no agents");
	let empty = Plugin::load("export const agents = {};").await.err().expect("no function");

	assert_eq!(nothing.message, r#"server.js must export "agents", an object with the function "detect""#);
	assert_eq!(empty.message, nothing.message);
}

#[tokio::test]
async fn driver_that_lacks_a_function_does_not_load() {
	let source = format!("{AGENTS} export const driver = {{ start() {{}}, onOutput() {{}} }};");

	let failure = Plugin::load_driver(&source).await.err().expect("the driver is not whole");

	assert_eq!(failure.message, r#"server.js must export "driver", an object with the function "onCommand""#);
}

#[tokio::test]
async fn import_of_an_unknown_module_does_not_load() {
	let source = format!("import {{ readFile }} from 'node:fs/promises';\n{AGENTS}");

	let failure = Plugin::load(&source).await.err().expect("there is no such module");

	assert!(failure.message.contains("node:fs/promises"), "{}", failure.message);
}
