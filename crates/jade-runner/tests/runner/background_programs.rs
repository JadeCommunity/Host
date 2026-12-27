use crate::support::Plugin;
use crate::support::bindings::exports::jade::host::program_events::EndedProgram;
use crate::support::bindings::exports::jade::host::program_events::Outcome;

/// A plugin that imports the programs that run beside it, and whose detection is
/// `body`. It logs what it hears of a program.
async fn plugin(body: &str) -> Plugin {
	let source = format!(
		"import {{ read, release, start }} from 'jade:host/background-programs';
		const limits = {{ timeoutMilliseconds: 5000, outputBytes: 1024 }};
		const answer = (agent) => {{ {body} }};
		export const agents = {{ detect: (agent) => (
			{{ version: String(answer(agent)), signIn: {{ tag: 'unknown' }}, support: {{ tag: 'supported' }} }}
		) }};
		export const programEvents = {{ onEnded: async (ended) => {{ console.log(JSON.stringify(ended)); return 1; }} }};"
	);

	return Plugin::load_with_events(&source).await.expect("the plugin loads");
}

#[tokio::test]
async fn start_gives_the_number_of_the_program() {
	let mut plugin = plugin("return start(agent, ['status'], '/project', limits);").await;

	assert_eq!(plugin.version("present").await.expect("an answer").as_deref(), Some("7"));
	assert_eq!(plugin.host().started, [("present".to_owned(), vec!["status".to_owned()], "/project".to_owned())]);
}

#[tokio::test]
async fn refusal_is_thrown_with_its_case() {
	let mut plugin =
		plugin("try { start(agent, [], '/project', limits); } catch (error) { return error.payload; }").await;

	for (program, payload) in [
		("absent", "not-found"),
		("careful", "argument-refused"),
		("many", "too-many-programs"),
		("secret", "not-declared"),
	] {
		assert_eq!(plugin.version(program).await.expect("an answer").as_deref(), Some(payload));
	}
}

#[tokio::test]
async fn output_comes_in_parts_as_bytes() {
	let mut plugin = plugin(
		"const part = read(7, 2, 3);
		release(7);
		return JSON.stringify([part instanceof Uint8Array, [...part], read(8, 0, 1)]);",
	)
	.await;

	assert_eq!(plugin.version("present").await.expect("an answer").as_deref(), Some("[true,[2,3,4],null]"));
	assert_eq!(plugin.host().released, [7]);
}

#[tokio::test]
async fn argument_of_a_wrong_type_is_named() {
	let mut plugin = plugin("return start(agent, [], undefined, limits);").await;

	let failure = plugin.version("present").await.expect_err("the folder is missing");

	assert_eq!(failure.message, "TypeError: start: folder: expected a string, found undefined");
	assert_eq!(plugin.host().started, []);
}

#[tokio::test]
async fn plugin_hears_how_a_program_ended() {
	let mut plugin = plugin("return '';").await;

	for (outcome, text) in [
		(Outcome::Exited(3), r#"{"tag":"exited","val":3}"#),
		(Outcome::Signaled, r#"{"tag":"signaled"}"#),
		(Outcome::NotStarted, r#"{"tag":"not-started"}"#),
		(Outcome::FolderRefused, r#"{"tag":"folder-refused"}"#),
		(Outcome::TimedOut, r#"{"tag":"timed-out"}"#),
		(Outcome::OutputTooLarge, r#"{"tag":"output-too-large"}"#),
	] {
		let ended = EndedProgram { program: 7, outcome, output_bytes: 10, standard_error: "why".to_owned() };

		plugin.on_ended(&ended).await.expect("what it returns has no meaning");

		let (_, logged) = plugin.host().log.last().expect("the plugin logs it");

		assert_eq!(*logged, format!(r#"{{"program":7,"outcome":{text},"outputBytes":10,"standardError":"why"}}"#));
	}
}

#[tokio::test]
async fn source_without_the_events_does_not_load() {
	let source = "export const agents = { detect: () => {} };";

	let failure = Plugin::load_with_events(source).await.err().expect("no events");

	assert_eq!(failure.message, r#"server.js must export "programEvents", an object with the function "onEnded""#);
	assert!(Plugin::load(source).await.is_ok(), "a plugin that starts no programs needs none");
}
