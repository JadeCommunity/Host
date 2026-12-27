use crate::support::Plugin;
use crate::support::bindings::exports::jade::host::change_events::FileRequest;
use crate::support::bindings::exports::jade::host::change_events::Look;

/// A plugin whose answer to a look is what it got, and to a file `content`.
async fn plugin(content: &str) -> Plugin {
	let source = format!(
		"import {{ answerFile, answerLook, fail }} from 'jade:host/changes';
		export const agents = {{ detect: () => {{}} }};
		export const changeEvents = {{
			onLook: (look) => look.files ? answerLook(look.number, JSON.stringify(look)) : fail(look.number, 'no'),
			onFile: async (request) => {{
				console.log(JSON.stringify(request));
				answerFile(request.number, {content});
			}},
		}};"
	);

	return Plugin::load_with_changes(&source).await.expect("the plugin loads");
}

fn look(files: bool) -> Look {
	return Look {
		number: 4,
		session: "session".to_owned(),
		folder: "/project".to_owned(),
		comparison: "mainBranch".to_owned(),
		edited: vec!["/project/a".to_owned()],
		files,
	};
}

fn file(old_path: Option<&str>) -> FileRequest {
	return FileRequest {
		number: 5,
		session: "session".to_owned(),
		comparison: "uncommitted".to_owned(),
		repository: "/project".to_owned(),
		path: "a".to_owned(),
		old_path: old_path.map(str::to_owned),
	};
}

#[tokio::test]
async fn look_and_its_answer_cross() {
	let mut plugin = plugin("undefined").await;

	plugin.on_look(&look(true)).await.expect("the call works");
	plugin.on_look(&look(false)).await.expect("the call works");

	let text = r#"{"number":4,"session":"session","folder":"/project","comparison":"mainBranch","edited":["/project/a"],"files":true}"#;

	assert_eq!(plugin.host().answers, [(4, text.to_owned()), (4, "no".to_owned())]);
}

#[tokio::test]
async fn content_of_a_file_crosses_in_each_case() {
	for (content, expected) in [
		("{ tag: 'patch', val: 7 }", "FileContent::Patch(7)"),
		("{ tag: 'binary' }", "FileContent::Binary"),
		("{ tag: 'too-large' }", "FileContent::TooLarge"),
		("{ tag: 'gone' }", "FileContent::Gone"),
	] {
		let mut plugin = plugin(content).await;

		plugin.on_file(&file(Some("b"))).await.expect("the call works");

		let (_, request) = plugin.host().log.last().expect("the plugin logs it");

		assert_eq!(plugin.host().answers, [(5, expected.to_owned())]);
		assert!(request.ends_with(r#""repository":"/project","path":"a","oldPath":"b"}"#), "{request}");
	}
}

#[tokio::test]
async fn content_that_does_not_fit_is_named() {
	let mut plugin = plugin("{ tag: 'text' }").await;

	let failure = plugin.on_file(&file(None)).await.expect_err("there is no such case");

	assert!(
		failure
			.message
			.starts_with("TypeError: answerFile: content.tag: expected \"patch\""),
		"{}",
		failure.message
	);
}

#[tokio::test]
async fn source_without_the_questions_does_not_load() {
	let source = "export const agents = { detect: () => {} }; export const changeEvents = { onLook() {} };";

	let failure = Plugin::load_with_changes(source).await.err().expect("one is missing");

	assert_eq!(failure.message, r#"server.js must export "changeEvents", an object with the function "onFile""#);
}
