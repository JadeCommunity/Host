//! What the clients of a host hear of the changes of its sessions, over the socket, from
//! a plugin in JavaScript that does what the file `mode` in the folder of the session says.

use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::agent::tests::support::Client;
use crate::agent::tests::support::Fixture;
use jade_protocol::ChangeMarks;
use jade_protocol::ChangedContent;
use jade_protocol::ChangedRepository;
use jade_protocol::ChangesReadFileResult;
use jade_protocol::ChangesSnapshot;
use jade_protocol::ErrorObject;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionMarks;
use jade_protocol::Update;
use jade_protocol::ViewKind;
use jade_protocol::ViewsSnapshot;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::time::Duration;
use std::time::Instant;
use tokio::time::sleep;

const MANIFEST: &str = r#"
identifier = "changes"
name = "Changes"
version = "0.1.0"
host_api_version = "0.7.2"
interfaces = ["background-programs"]
programs = ["sh", "cat"]
server = "server.js"

[[views]]
kind = "changes"
name = "What changed"
icon = "server.js"
"#;

/// It has no agent, so nothing but the questions about changes starts its programs.
const SOURCE: &str = r#"
import { answerFile, answerLook, fail } from "jade:host/changes";
import { read, release, start } from "jade:host/background-programs";

export const agents = { detect: () => { throw new Error("there is no agent"); } };

const limits = { timeoutMilliseconds: 20_000, outputBytes: 16 * 1024 * 1024 };
const looks = new Map();
const files = new Map();
const folders = new Map();
const late = [];

const marks = { linesAdded: 3, linesRemoved: 1, branch: "topic", worktrees: 1 };

const changed = (path) => ({ path, change: "modified", linesAdded: 1, linesRemoved: 0 });

const answer = (look, name, list) => {
	const edited = { files: list, count: list.length, linesAdded: list.length, linesRemoved: 0 };
	const repository = { folder: look.folder, name, comparedWith: look.comparison, edited };

	answerLook(look.number, JSON.stringify({ marks, repositories: look.files ? [repository] : [] }));
};

const finish = (look, mode) => {
	switch (mode) {
		case "silent": return;
		case "late": late.push(look); return;
		case "fail": return fail(look.number, "git is not there");
		case "invalid": return answerLook(look.number, "nothing");
		case "large": return answer(look, mode, Array.from({ length: 10_000 }, (_, index) => changed("file-" + index)));
	}

	answer(look, mode, look.edited.map(changed));

	for (const old of late.splice(0)) answer(old, "late", []);
};

export const changeEvents = {
	onLook: (look) => {
		// A session that is gone leaves a line where it worked, which the test reads.
		if (look.folder === "") {
			start("sh", ["-c", 'echo "gone $0" >> looks', look.session], folders.get(look.session), limits);
			return answerLook(look.number, "{}");
		}

		folders.set(look.session, look.folder);

		const script = 'echo "$0" >> looks; cat mode';

		looks.set(start("sh", ["-c", script, look.comparison + " " + look.files], look.folder, limits), look);
	},
	onFile: (request) => {
		if (request.path === "throw") throw new RangeError("no such file");
		if (request.path === "icon.png") return answerFile(request.number, { tag: "binary" });
		if (request.path === "nothing") return answerFile(request.number, { tag: "patch", val: 4_000_000 });

		files.set(start("cat", [request.path], request.repository, limits), request);
	},
};

export const programEvents = { onEnded: ({ program, outcome, outputBytes }) => {
	const look = looks.get(program);

	if (look) {
		const mode = new TextDecoder().decode(read(program, 0, 100)).trim();
		looks.delete(program);
		release(program);
		return finish(look, mode);
	}

	if (!files.has(program)) return;

	const { number } = files.get(program);

	if (outcome.tag === "output-too-large") return answerFile(number, { tag: "too-large" });
	if (outputBytes === 0) return answerFile(number, { tag: "gone" });
	answerFile(number, { tag: "patch", val: program });
} };
"#;

const PLUGIN: &str = "changes";

/// How long a test waits for what must not come.
const QUIET: Duration = Duration::from_millis(1200);

struct Host {
	fixture: Fixture,

	/// Follows the views, and asks for everything.
	client: Client,

	/// Follows the changes. The updates of two topics come in no order, so each has a
	/// client of its own.
	viewer: Client,

	session: SessionIdentifier,
}

impl Host {
	/// A host with a session in the project `first`, whose agent edits files in its first
	/// turn. The client follows the views.
	async fn new() -> Self {
		let diff = |identifier: &str, path: &str| {
			let update = json!({
				"kind": "session/diff", "session": "", "diff": identifier, "path": path, "newText": "new\n",
			});

			return print(&json!({ "type": "update", "update": update }));
		};

		let edits = [diff("1", "/elsewhere/a"), diff("2", "b"), diff("3", "/elsewhere/a"), done("turnEnded")];
		let mut fixture = Fixture::new(&json!({ "prompt": edits }));

		fs::write(fixture.folder("first").join("mode"), "usual").expect("the mode");
		fs::write(fixture.folder("second").join("mode"), "usual").expect("the mode");
		fixture.add_plugin(PLUGIN, MANIFEST, SOURCE).await;

		let mut client = fixture.client().await;
		let session: Session = client
			.call_ok("session/create", &json!({ "project": "first", "agent": "scripted" }))
			.await;

		client.subscribe_from("views", None).await;

		let viewer = fixture.client().await;

		return Self { fixture, client, viewer, session: session.identifier };
	}

	fn set_mode(&self, mode: &str) {
		fs::write(self.fixture.folder("first").join("mode"), mode).expect("the mode");
	}

	/// The looks so far, each with its comparison and whether it was for the files.
	fn looks(&self) -> Vec<String> {
		return fs::read_to_string(self.fixture.folder("first").join("looks"))
			.unwrap_or_default()
			.lines()
			.map(str::to_owned)
			.collect();
	}

	fn topic(&self, comparison: &str) -> String {
		return format!("changes/{PLUGIN}/{comparison}/{}", self.session);
	}

	fn parameters(&self) -> Value {
		return json!({ "plugin": PLUGIN, "session": self.session, "comparison": "mainBranch" });
	}

	/// Opens the view of the changes since the main branch.
	async fn open(&mut self) {
		let topic = self.topic("mainBranch");

		self.viewer.subscribe_from(&topic, None).await;
	}

	/// Runs a turn of the agent.
	async fn prompt(&mut self) {
		self.client.prompt(&self.session, "Work").await.expect("the prompt is taken");
	}

	async fn refresh(&mut self) -> Result<Value, ErrorObject> {
		return self.client.call("changes/refresh", &self.parameters()).await;
	}

	async fn read_file(&mut self, path: &str) -> Result<ChangedContent, ErrorObject> {
		let mut parameters = self.parameters();
		parameters["repository"] = json!(self.fixture.folder("first"));
		parameters["path"] = json!(path);

		let result = self.client.call("changes/read_file", &parameters).await?;

		return Ok(serde_json::from_value::<ChangesReadFileResult>(result)
			.expect("the result decodes")
			.content);
	}
}

/// The next changes that `matches` takes.
async fn until_changes(
	client: &mut Client,
	matches: impl Fn(&ChangesSnapshot) -> bool + Send + Sync,
) -> ChangesSnapshot {
	let updates = client
		.updates_until(|update| return matches!(update, Update::ChangesSnapshot(snapshot) if matches(snapshot)))
		.await;

	let Some(Update::ChangesSnapshot(snapshot)) = updates.into_iter().last() else {
		panic!("the last update matches");
	};

	return snapshot;
}

async fn until_known(client: &mut Client) -> ChangedRepository {
	let snapshot = until_changes(client, |snapshot| return snapshot.repositories.is_some()).await;

	assert_eq!(snapshot.problem, None);

	return snapshot
		.repositories
		.and_then(|mut all| return all.pop())
		.expect("a repository");
}

async fn until_marks(client: &mut Client) -> SessionMarks {
	let updates = client
		.updates_until(|update| return matches!(update, Update::ViewsMarks(_)))
		.await;

	let Some(Update::ViewsMarks(marks)) = updates.into_iter().last() else {
		panic!("the last update matches");
	};

	return marks;
}

async fn until_views(client: &mut Client) -> ViewsSnapshot {
	let updates = client
		.updates_until(|update| return matches!(update, Update::ViewsSnapshot(_)))
		.await;

	let Some(Update::ViewsSnapshot(views)) = updates.into_iter().last() else {
		panic!("the last update matches");
	};

	return views;
}

fn usual_marks() -> ChangeMarks {
	return ChangeMarks { lines_added: 3, lines_removed: 1, branch: Some("topic".to_owned()), worktrees: 1 };
}

fn is_unknown_topic(error: &ErrorObject) -> bool {
	return error.code == error_code::UNKNOWN_TOPIC;
}

#[tokio::test]
async fn a_client_hears_of_the_view_and_of_the_marks_and_nobody_looks_for_the_files() {
	let mut host = Host::new().await;
	let views = until_views(&mut host.client).await.views;
	let [view] = views.as_slice() else {
		panic!("one plugin has a view: {views:?}");
	};

	assert_eq!((view.plugin.as_str(), &view.kind, view.name.as_str()), (PLUGIN, &ViewKind::Changes, "What changed"));
	assert!(view.icon.is_some());

	host.prompt().await;

	assert_eq!(
		until_marks(&mut host.client).await,
		SessionMarks { plugin: view.plugin.clone(), session: host.session.clone(), marks: Some(usual_marks()) }
	);

	let looks = host.looks();

	assert!(looks.iter().all(|look| return look == "mainBranch false"), "{looks:?}");
}

#[tokio::test]
async fn two_clients_that_open_the_view_see_the_same_and_only_then_edits_are_looked_at() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;

	let mut other = host.fixture.client().await;
	host.open().await;
	other.subscribe_from(&host.topic("mainBranch"), None).await;

	let seen = until_known(&mut host.viewer).await;
	let folder = host.fixture.folder("first");
	let paths: Vec<&str> = seen.edited.files.iter().map(|file| return file.path.as_str()).collect();

	assert_eq!(seen, until_known(&mut other).await);
	assert_eq!((seen.name.as_str(), seen.compared_with.as_str()), ("usual", "mainBranch"));
	assert_eq!(paths, ["/elsewhere/a", folder.join("b").to_str().expect("a path")]);

	other.subscribe_from(&host.topic("uncommitted"), None).await;
	assert_eq!(until_known(&mut other).await.compared_with, "uncommitted");

	drop(other);
	host.set_mode("renamed");
	host.prompt().await;

	assert_eq!(
		until_changes(&mut host.viewer, |changes| return changes.repositories.is_some())
			.await
			.repositories
			.map(|all| return all[0].name.clone()),
		Some("renamed".to_owned())
	);
}

#[tokio::test]
async fn many_edits_in_a_row_are_few_looks_and_a_closed_view_costs_none() {
	let mut host = Host::new().await;
	let edits: Vec<Value> = (0..50)
		.map(|index| {
			let update = json!({
				"kind": "session/diff", "session": "", "diff": index.to_string(), "path": format!("/{index}"),
				"newText": "",
			});

			return print(&json!({ "type": "update", "update": update }));
		})
		.collect();

	// The turn does not end, so only the edits make the host look.
	host.fixture.write_script(&json!({ "prompt": edits }));
	host.client
		.call("session/close", &json!({ "session": host.session }))
		.await
		.expect("the agent ends");
	sleep(QUIET).await;

	host.open().await;
	until_known(&mut host.viewer).await;

	let before = host.looks().len();
	host.prompt().await;
	until_changes(&mut host.viewer, |changes| {
		return changes
			.repositories
			.as_ref()
			.is_some_and(|all| return all[0].edited.count == 50);
	})
	.await;

	assert!((1..=3).contains(&(host.looks().len() - before)), "{:?}", host.looks());
}

#[tokio::test]
async fn a_plugin_that_does_not_answer_is_a_problem_and_a_late_answer_changes_nothing() {
	let mut host = Host::new().await;
	host.open().await;
	until_known(&mut host.viewer).await;

	host.set_mode("late");
	host.refresh().await.expect("the host looks");

	let changes = until_changes(&mut host.viewer, |changes| return changes.problem.is_some()).await;

	assert_eq!(changes.problem.as_deref(), Some("the plugin did not answer within 3 seconds"));
	assert_eq!(changes.repositories.map(|all| return all[0].name.clone()), Some("usual".to_owned()));

	// The plugin answers the new question first, and then the old one.
	host.set_mode("new");
	host.refresh().await.expect("the host looks");
	assert_eq!(until_known(&mut host.viewer).await.name, "new");

	let mut other = host.fixture.client().await;
	sleep(QUIET).await;
	other.subscribe_from(&host.topic("mainBranch"), None).await;
	assert_eq!(until_known(&mut other).await.name, "new");
}

#[tokio::test]
async fn a_plugin_that_fails_says_why_and_its_marks_go() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;

	host.set_mode("fail");
	host.open().await;

	let changes = until_changes(&mut host.viewer, |changes| return changes.problem.is_some()).await;

	assert_eq!(changes, ChangesSnapshot { repositories: None, problem: Some("git is not there".to_owned()) });
	assert_eq!(until_marks(&mut host.client).await.marks, None);

	host.set_mode("invalid");
	host.refresh().await.expect("the host looks");

	let problem = until_changes(&mut host.viewer, |changes| return changes.problem.is_some())
		.await
		.problem
		.expect("a problem");

	assert!(problem.starts_with("the answer of the plugin is not valid: "), "{problem}");

	host.set_mode("usual");
	host.refresh().await.expect("the host looks");
	until_known(&mut host.viewer).await;
	assert_eq!(until_marks(&mut host.client).await.marks, Some(usual_marks()));
}

#[tokio::test]
async fn a_plugin_that_goes_off_takes_what_it_said_along_and_comes_back() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;
	host.open().await;
	until_known(&mut host.viewer).await;

	// One look runs while the plugin goes.
	host.set_mode("silent");
	host.refresh().await.expect("the host looks");

	let switch = |enabled: bool| return json!({ "plugin": PLUGIN, "enabled": enabled });
	host.client
		.call("plugin/switch", &switch(false))
		.await
		.expect("the plugin goes off");

	until_changes(&mut host.viewer, |changes| return *changes == ChangesSnapshot::default()).await;
	assert_eq!(until_views(&mut host.client).await, ViewsSnapshot::default());

	let error = host.refresh().await.expect_err("there is no view");
	assert_eq!(error.code, error_code::VIEW_NOT_FOUND);
	assert_eq!(host.read_file("mode").await.expect_err("there is no view").code, error_code::VIEW_NOT_FOUND);

	host.set_mode("usual");
	host.client
		.call("plugin/switch", &switch(true))
		.await
		.expect("the plugin goes on");

	assert_eq!(until_views(&mut host.client).await.views.len(), 1);
	assert_eq!(until_known(&mut host.viewer).await.name, "usual");
}

#[tokio::test]
async fn a_list_of_10000_files_keeps_1000_and_its_numbers() {
	let mut host = Host::new().await;
	host.set_mode("large");
	host.open().await;

	let edited = until_known(&mut host.viewer).await.edited;

	assert_eq!((edited.files.len(), edited.count, edited.lines_added), (1000, 10_000, 10_000));
}

#[tokio::test]
async fn a_file_comes_on_request_within_bounds() {
	let mut host = Host::new().await;
	let folder = host.fixture.folder("first");

	fs::write(folder.join("huge"), vec![b'x'; 20_000_000]).expect("a file");
	fs::write(folder.join("large"), vec![b'x'; 5_000_000]).expect("a file");
	fs::write(folder.join("damaged"), b"+caf\xe9\n").expect("a file");
	fs::write(folder.join("empty"), "").expect("a file");

	assert!(matches!(host.read_file("huge").await, Ok(ChangedContent::TooLarge(_))), "the plugin says it");
	assert!(matches!(host.read_file("large").await, Ok(ChangedContent::TooLarge(_))), "the host says it");
	assert!(matches!(host.read_file("icon.png").await, Ok(ChangedContent::Binary(_))));
	assert!(matches!(host.read_file("empty").await, Ok(ChangedContent::Gone(_))));

	let Ok(ChangedContent::Patch(patch)) = host.read_file("damaged").await else {
		panic!("the file has a patch");
	};

	assert_eq!(patch.patch, "+caf\u{fffd}\n");

	for (path, problem) in
		[("throw", "RangeError: no such file"), ("nothing", "the host keeps no output of the program")]
	{
		let error = host.read_file(path).await.expect_err("the plugin has no answer");

		assert_eq!(error.code, error_code::VIEW_FAILED);
		assert!(error.message.contains(problem), "{}", error.message);
	}
}

#[tokio::test]
async fn what_is_known_of_a_session_goes_when_it_settles_and_when_it_is_removed() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;

	let session = json!({ "session": host.session });
	host.client.call("session/settle", &session).await.expect("the session settles");
	assert_eq!(until_marks(&mut host.client).await.marks, None);

	// A person can still look at a session that they settled.
	host.open().await;
	until_known(&mut host.viewer).await;

	host.client
		.call("session/bring_back", &session)
		.await
		.expect("the session comes back");
	assert_eq!(until_marks(&mut host.client).await.marks, Some(usual_marks()));

	host.client
		.call("project/remove", &json!({ "project": "first" }))
		.await
		.expect("the project goes");

	assert_eq!(until_marks(&mut host.client).await.marks, None);
	assert_eq!(host.refresh().await.expect_err("the session is gone").code, error_code::SESSION_NOT_FOUND);
}

#[tokio::test]
async fn a_host_that_starts_again_finds_the_marks_without_a_turn() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;
	host.fixture.restart().await;

	let mut client = host.fixture.client().await;
	client.subscribe_from("views", None).await;
	let mut marks = until_views(&mut client).await.marks;

	if marks.is_empty() {
		marks.push(until_marks(&mut client).await);
	}

	assert_eq!(marks.pop().and_then(|marks| return marks.marks), Some(usual_marks()));
}

#[tokio::test]
async fn topics_of_what_is_not_there_are_unknown() {
	let mut host = Host::new().await;
	let session = host.session.clone();

	for topic in [
		format!("changes/scripted/mainBranch/{session}"),
		format!("changes/{PLUGIN}/lastTurn/{session}"),
		format!("changes/{PLUGIN}/mainBranch/none"),
		format!("changes/{PLUGIN}/{session}"),
	] {
		let error = host
			.client
			.call("subscribe", &json!({ "topic": topic }))
			.await
			.expect_err("there is no such topic");

		assert!(is_unknown_topic(&error), "{topic}: {error:?}");
	}
}

#[tokio::test]
async fn sessions_go_on_while_the_plugin_is_silent() {
	let mut host = Host::new().await;
	host.set_mode("silent");
	host.open().await;
	host.client.subscribe(&host.session).await;

	let started = Instant::now();
	host.prompt().await;
	host.client.updates_until(crate::agent::tests::script::ends_turn).await;

	assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
}

/// Waits until the plugin heard that the session is gone, as often as `times` says.
async fn until_gone(host: &Host, times: usize) {
	let line = format!("gone {}", host.session);
	let started = Instant::now();

	loop {
		let looks = host.looks();

		if looks.iter().filter(|look| return **look == line).count() >= times {
			return;
		}

		assert!(started.elapsed() < Duration::from_secs(20), "{looks:?}");
		sleep(Duration::from_millis(20)).await;
	}
}

#[tokio::test]
async fn a_plugin_forgets_a_session_that_is_deleted_and_not_one_that_settles() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;

	let session = json!({ "session": host.session });
	host.client.call("session/settle", &session).await.expect("the session settles");
	assert_eq!(until_marks(&mut host.client).await.marks, None);
	sleep(QUIET).await;
	assert!(!host.looks().iter().any(|look| return look.starts_with("gone")), "{:?}", host.looks());

	// It is settled already, so nothing else of it changes.
	host.client
		.call("session/delete", &session)
		.await
		.expect("the session is deleted");
	until_gone(&host, 1).await;

	// One that comes back is known again, and gone again when it is deleted again.
	host.client
		.call("session/bring_back", &session)
		.await
		.expect("the session comes back");
	assert_eq!(until_marks(&mut host.client).await.marks, Some(usual_marks()));
	host.client
		.call("session/delete", &session)
		.await
		.expect("the session is deleted");
	until_gone(&host, 2).await;
}

#[tokio::test]
async fn a_session_that_is_deleted_while_it_works_is_gone_once_its_turn_ended() {
	let mut host = Host::new().await;
	let steps = [json!({ "sleep": 1500 }), done("turnEnded")];

	// The plugin knows it from a first turn.
	host.prompt().await;
	until_marks(&mut host.client).await;

	host.fixture.write_script(&json!({ "prompt": steps }));
	host.client
		.call("session/close", &json!({ "session": host.session }))
		.await
		.expect("the agent ends");

	host.prompt().await;
	host.client
		.call("session/delete", &json!({ "session": host.session }))
		.await
		.expect("the session is deleted");

	sleep(Duration::from_millis(500)).await;
	assert!(!host.looks().iter().any(|look| return look.starts_with("gone")), "{:?}", host.looks());

	until_gone(&host, 1).await;
	sleep(QUIET).await;
	assert!(host.looks().last().is_some_and(|look| return look.starts_with("gone")), "{:?}", host.looks());
}

#[tokio::test]
async fn a_plugin_forgets_the_sessions_of_a_project_that_is_removed() {
	let mut host = Host::new().await;
	host.prompt().await;
	until_marks(&mut host.client).await;

	host.client
		.call("project/remove", &json!({ "project": "first" }))
		.await
		.expect("the project goes");

	until_gone(&host, 1).await;
}
