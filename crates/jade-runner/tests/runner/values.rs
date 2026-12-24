use crate::support::Plugin;
use crate::support::bindings::exports::jade::host::agents::SignIn;
use crate::support::bindings::exports::jade::host::agents::Support;
use crate::support::bindings::exports::jade::host::driver::Action;
use crate::support::bindings::exports::jade::host::driver::Command;
use crate::support::bindings::exports::jade::host::driver::ConfigurationChange;
use crate::support::bindings::exports::jade::host::driver::ListingAnswer;
use crate::support::bindings::exports::jade::host::driver::ModelChoice;
use crate::support::bindings::exports::jade::host::driver::PermissionAnswer;
use crate::support::bindings::exports::jade::host::driver::QuestionAnswer;
use crate::support::bindings::exports::jade::host::driver::SessionStart;
use crate::support::bindings::jade::host::settings::Setting;
use crate::support::bindings::jade::host::settings::Value;

/// Returns what the plugin got, as the bytes of its JSON.
const ECHO: &str = "[{ tag: 'write', val: new TextEncoder().encode(JSON.stringify(got)) }]";

fn written(actions: &[Action]) -> &str {
	let [Action::Write(bytes)] = actions else {
		panic!("{actions:?}");
	};

	return std::str::from_utf8(bytes).expect("a text");
}

#[tokio::test]
async fn status_crosses_with_each_of_its_cases() {
	let source = "
		const statuses = {
			known: { version: '1.0.0', signIn: { tag: 'signed-in' }, support: { tag: 'supported' } },
			old: { signIn: { tag: 'required', val: 'Sign in' }, support: { tag: 'unsupported', val: 'Update' } },
			bare: { version: null, signIn: { tag: 'unknown' }, support: { tag: 'supported' } },
		};
		export const agents = { detect: (agent) => statuses[agent] };
	";
	let mut plugin = Plugin::load(source).await.expect("the plugin loads");

	let known = plugin.detect("known").await.expect("an answer");
	let old = plugin.detect("old").await.expect("an answer");
	let bare = plugin.detect("bare").await.expect("an answer");

	assert_eq!(known.version.as_deref(), Some("1.0.0"));
	assert!(matches!((known.sign_in, known.support), (SignIn::SignedIn, Support::Supported)));
	assert_eq!((old.version, bare.version), (None, None));
	assert!(matches!(old.sign_in, SignIn::Required(hint) if hint == "Sign in"));
	assert!(matches!(old.support, Support::Unsupported(hint) if hint == "Update"));
	assert!(matches!(bare.sign_in, SignIn::Unknown));
}

#[tokio::test]
async fn settings_cross_with_their_types() {
	let mut plugin = Plugin::detecting(
		"(agent, settings) => settings.map(({ key, value }) => `${key}:${value.tag}:${typeof value.val}:${value.val}`).join()",
	)
	.await;

	let settings = [
		Setting { key: "model".to_owned(), value: Value::Text("small".to_owned()) },
		Setting { key: "share".to_owned(), value: Value::Number(0.5) },
		Setting { key: "limit".to_owned(), value: Value::Integer(i64::MAX) },
		Setting { key: "quiet".to_owned(), value: Value::Boolean(true) },
	];

	let status = plugin.detect_with("pi", &settings).await.expect("an answer");

	assert_eq!(
		status.version.as_deref(),
		Some(
			"model:text:string:small,share:number:number:0.5,limit:integer:bigint:9223372036854775807,quiet:boolean:boolean:true"
		)
	);
}

#[tokio::test]
async fn session_that_starts_crosses_and_gives_its_launch() {
	let mut plugin = Plugin::driving(
		"start: (got) => ({
			arguments: ['--session', got.session],
			environment: [{ name: 'START', value: JSON.stringify(got) }],
			actions: [{ tag: 'end-turn' }, { tag: 'stop' }],
		}),",
	)
	.await;

	let mut session = SessionStart {
		session: "one".to_owned(),
		agent: "pi".to_owned(),
		folder: "/project".to_owned(),
		agent_session: Some("pi-1".to_owned()),
		plan: "{}".to_owned(),
		model: Some(ModelChoice { model: "large".to_owned(), effort: None }),
		mode: Some("ask".to_owned()),
		settings: Vec::new(),
	};

	let launch = plugin.start_session(&session).await.expect("a launch");

	assert_eq!(launch.arguments, ["--session", "one"]);
	assert_eq!(launch.environment[0].name, "START");
	assert_eq!(
		launch.environment[0].value,
		r#"{"session":"one","agent":"pi","folder":"/project","agentSession":"pi-1","plan":"{}","model":{"model":"large"},"mode":"ask","settings":[]}"#
	);
	assert!(matches!(launch.actions.as_slice(), [Action::EndTurn(None), Action::Stop]), "{:?}", launch.actions);

	session.agent_session = None;
	session.model = None;
	session.mode = None;

	let launch = plugin.start_session(&session).await.expect("a launch");

	assert_eq!(
		launch.environment[0].value,
		r#"{"session":"one","agent":"pi","folder":"/project","plan":"{}","settings":[]}"#
	);
}

#[tokio::test]
async fn commands_cross_with_each_of_their_cases() {
	let mut plugin = Plugin::driving(&format!("onCommand: (session, got) => {ECHO},")).await;

	let commands = [
		(Command::Prompt("[]".to_owned()), r#"{"tag":"prompt","val":"[]"}"#),
		(Command::Cancel, r#"{"tag":"cancel"}"#),
		(
			Command::AnswerPermission(PermissionAnswer { request: "one".to_owned(), option: "allow".to_owned() }),
			r#"{"tag":"answer-permission","val":{"request":"one","option":"allow"}}"#,
		),
		(
			Command::AnswerQuestion(QuestionAnswer { question: "one".to_owned(), answer: "{}".to_owned() }),
			r#"{"tag":"answer-question","val":{"question":"one","answer":"{}"}}"#,
		),
		(
			Command::ChangeConfiguration(ConfigurationChange { option: "mode".to_owned(), value: "{}".to_owned() }),
			r#"{"tag":"change-configuration","val":{"option":"mode","value":"{}"}}"#,
		),
	];

	for (command, expected) in commands {
		let actions = plugin.on_command(&command).await.expect("the actions");

		assert_eq!(written(&actions), expected);
	}
}

#[tokio::test]
async fn actions_cross_with_each_of_their_cases() {
	let mut plugin = Plugin::driving(
		"onOutput: (session, line) => [
			{ tag: 'emit', val: line },
			{ tag: 'write', val: new Uint8Array([0, 127, 128, 255]) },
			{ tag: 'ask-permission', val: 'permission' },
			{ tag: 'ask-question', val: 'question' },
			{ tag: 'end-turn', val: 'reason' },
			{ tag: 'sign-in-required', val: session },
			{ tag: 'stop' },
		],",
	)
	.await;

	let actions = plugin.on_output("Añ€😀").await.expect("the actions");

	let expected = "[Action::Emit(\"Añ€😀\"), Action::Write([0, 127, 128, 255]), Action::AskPermission(\"permission\"), \
		Action::AskQuestion(\"question\"), Action::EndTurn(Some(\"reason\")), Action::SignInRequired(\"session\"), Action::Stop]";

	assert_eq!(format!("{actions:?}"), expected);
}

#[tokio::test]
async fn bytes_cross_whole() {
	let mut plugin = Plugin::driving(
		"onOutput: () => [{ tag: 'write', val: Uint8Array.from({ length: 100_000 }, (_, index) => index % 256) }],",
	)
	.await;

	let actions = plugin.on_output("").await.expect("the actions");
	let [Action::Write(bytes)] = actions.as_slice() else {
		panic!("the plugin writes once");
	};

	assert_eq!(bytes.len(), 100_000);
	assert!(
		bytes
			.iter()
			.enumerate()
			.all(|(index, byte)| return usize::from(*byte) == index % 256)
	);
}

#[tokio::test]
async fn exit_and_listing_cross() {
	let mut plugin = Plugin::driving(
		"onExit: (session, code) => [{ tag: 'emit', val: String(code) }],
		listModels: (agent) => ({ arguments: [agent], environment: [], input: new TextEncoder().encode('list') }),
		onListingOutput: (agent, line) => ({
			more: { tag: 'write', val: new TextEncoder().encode('ask') },
			last: { tag: 'offer', val: 'offer' },
			before: 'offer of 0.6',
			wrong: { tag: 'stop' },
		})[line],",
	)
	.await;

	let code = plugin.on_exit(Some(-1)).await.expect("the actions");
	let signal = plugin.on_exit(None).await.expect("the actions");
	let listing = plugin.list_models("pi").await.expect("a listing");

	assert!(matches!(code.as_slice(), [Action::Emit(text)] if text == "-1"), "{code:?}");
	assert!(matches!(signal.as_slice(), [Action::Emit(text)] if text == "undefined"), "{signal:?}");
	assert_eq!((listing.arguments, listing.input), (vec!["pi".to_owned()], b"list".to_vec()));

	let nothing = plugin.on_listing_output("first").await.expect("an answer");
	let more = plugin.on_listing_output("more").await.expect("an answer");
	let last = plugin.on_listing_output("last").await.expect("an answer");
	let before = plugin.on_listing_output("before").await.expect("an answer");
	let wrong = plugin.on_listing_output("wrong").await.expect_err("no such answer");

	assert!(nothing.is_none(), "{nothing:?}");
	assert!(matches!(&more, Some(ListingAnswer::Write(bytes)) if bytes == b"ask"), "{more:?}");
	assert!(matches!(&last, Some(ListingAnswer::Offer(offer)) if offer == "offer"), "{last:?}");
	assert!(matches!(&before, Some(ListingAnswer::Offer(offer)) if offer == "offer of 0.6"), "{before:?}");
	assert!(wrong.message.contains("\"write\" or \"offer\""), "{}", wrong.message);
}

#[tokio::test]
async fn half_of_a_character_becomes_the_replacement_character() {
	let mut plugin = Plugin::detecting("() => 'a😀'.slice(0, 2)").await;

	let version = plugin.version("pi").await.expect("an answer").expect("a text");

	assert!(version.starts_with("a\u{fffd}"), "{version:?}");
}

#[tokio::test]
async fn value_that_does_not_fit_is_named_with_its_place() {
	let mut plugin = Plugin::driving(
		"onOutput: (session, line) => ({
			nothing: undefined,
			tag: [{ tag: 'stop' }, { tag: 'print' }],
			text: [{ tag: 'emit', val: { kind: 'session/message' } }],
			bytes: [{ tag: 'write', val: 'hello' }],
		})[line],",
	)
	.await;

	for (line, mismatch) in [
		("nothing", "expected an array, found undefined"),
		("text", "[0].val: expected a string, found object"),
		("bytes", "[0].val: expected a Uint8Array, found the string \"hello\""),
	] {
		let failure = plugin.on_output(line).await.expect_err("the value does not fit");

		assert_eq!(failure.message, format!("driver.onOutput returned a value that the host cannot take: {mismatch}"));
	}

	let failure = plugin.on_output("tag").await.expect_err("there is no such action");

	assert!(failure.message.contains("[1].tag: expected \"emit\", "), "{}", failure.message);
	assert!(failure.message.ends_with("found the string \"print\""), "{}", failure.message);
}
