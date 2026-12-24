use crate::support::Plugin;

/// A plugin that imports the programs, and whose detection is `body`.
async fn plugin(body: &str) -> Plugin {
	let source = format!(
		"import {{ find, run }} from 'jade:host/programs';
		const limits = {{ timeoutMilliseconds: 5000, outputBytes: 1024 }};
		const answer = (agent) => {{ {body} }};
		export const agents = {{ detect: (agent) => (
			{{ version: String(answer(agent)), signIn: {{ tag: 'unknown' }}, support: {{ tag: 'supported' }} }}
		) }};"
	);

	return Plugin::load(&source).await.expect("the plugin loads");
}

#[tokio::test]
async fn find_gives_the_path_or_nothing() {
	let mut plugin = plugin("return find(agent);").await;

	assert_eq!(plugin.version("present").await.expect("an answer").as_deref(), Some("/programs/present"));
	assert_eq!(plugin.version("absent").await.expect("an answer").as_deref(), Some("undefined"));
}

#[tokio::test]
async fn run_gives_what_the_program_wrote() {
	let mut plugin = plugin("return JSON.stringify(run(agent, ['--version'], limits));").await;

	let output = plugin.version("present").await.expect("an answer");

	assert_eq!(
		output.as_deref(),
		Some(r#"{"exitCode":3,"standardOutput":"5000 ms, 1024 bytes","standardError":"warning"}"#)
	);
	assert_eq!(plugin.host().runs, [("present".to_owned(), vec!["--version".to_owned()])]);
}

#[tokio::test]
async fn failure_of_a_run_is_thrown_with_its_case() {
	let mut plugin = plugin("try { run(agent, [], limits); } catch (error) { return error.payload; }").await;

	for (program, payload) in
		[("absent", "not-found"), ("slow", "timed-out"), ("loud", "output-too-large"), ("secret", "not-declared")]
	{
		assert_eq!(plugin.version(program).await.expect("an answer").as_deref(), Some(payload));
	}
}

#[tokio::test]
async fn failure_of_a_run_that_nothing_catches_names_the_program() {
	let mut plugin = plugin("return run(agent, [], limits);").await;

	let failure = plugin.version("absent").await.expect_err("the program is missing");

	assert_eq!(failure.message, "ComponentError: absent: it is not on the PATH of the host");
	assert!(failure.stack.contains("server.js:3:"), "{}", failure.stack);
}

#[tokio::test]
async fn argument_of_a_wrong_type_is_named() {
	let mut plugin = plugin("return run(agent, ['--version', 4], limits);").await;

	let failure = plugin.version("present").await.expect_err("the arguments are wrong");

	assert_eq!(failure.message, "TypeError: run: arguments[1]: expected a string, found int");
	assert_eq!(plugin.host().runs, []);
}
