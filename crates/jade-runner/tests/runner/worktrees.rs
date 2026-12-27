use crate::support::Plugin;
use crate::support::bindings::exports::jade::host::worktree_events::CheckRequest;
use crate::support::bindings::exports::jade::host::worktree_events::ListRequest;

const AGENTS: &str = "export const agents = { detect: () => {} };";

#[tokio::test]
async fn questions_about_repositories_and_their_answers_cross() {
	let source = format!(
		"import {{ answerCheck, answerList, fail }} from 'jade:host/worktrees';
		{AGENTS}
		export const worktreeEvents = {{
			onList: (request) => answerList(request.number, JSON.stringify(request)),
			onCheck: async (request) => {{
				answerCheck(request.number, JSON.stringify(request));
				fail(request.number, 'no');
			}},
		}};"
	);
	let mut plugin = Plugin::load_with_worktrees(&source).await.expect("the plugin loads");

	let list = ListRequest { number: 3, folder: "/project".to_owned() };
	let check =
		CheckRequest { number: 4, repository: "/project".to_owned(), folder: "/Worktrees/project/fix".to_owned() };

	plugin.on_list(&list).await.expect("the call works");
	plugin.on_check(&check).await.expect("the call works");

	assert_eq!(
		plugin.host().answers,
		[
			(3, r#"list {"number":3,"folder":"/project"}"#.to_owned()),
			(4, r#"check {"number":4,"repository":"/project","folder":"/Worktrees/project/fix"}"#.to_owned()),
			(4, "no".to_owned()),
		]
	);
}

#[tokio::test]
async fn a_plugin_that_knows_repositories_must_answer_both_questions() {
	let source = format!("{AGENTS} export const worktreeEvents = {{ onList: () => {{}} }};");
	let failure = Plugin::load_with_worktrees(&source).await.err().expect("the load fails");

	assert_eq!(failure.message, "server.js must export \"worktreeEvents\", an object with the function \"onCheck\"");
}

#[tokio::test]
async fn an_answer_that_is_no_text_is_refused() {
	let source = format!(
		"import {{ answerList }} from 'jade:host/worktrees';
		{AGENTS}
		export const worktreeEvents = {{ onList: ({{ number }}) => answerList(number, {{}}), onCheck: () => {{}} }};"
	);
	let mut plugin = Plugin::load_with_worktrees(&source).await.expect("the plugin loads");
	let list = ListRequest { number: 3, folder: "/project".to_owned() };
	let failure = plugin.on_list(&list).await.expect_err("the call fails");

	assert!(failure.message.contains("answerList") && failure.message.contains("answer"), "{failure:?}");
	assert_eq!(plugin.host().answers, []);
}
