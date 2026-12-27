//! Sessions that start in a worktree (T-0248), with real repositories in the folder of the
//! fixture.

use super::script::done;
use super::script::ends_turn;
use super::script::texts_of;
use super::support::AGENT;
use super::support::Client;
use super::support::Fixture;
use crate::agent::SessionOptions;
use crate::test_support::within;
use crate::worktree::tests::support::empty_repository;
use crate::worktree::tests::support::git;
use crate::worktree::tests::support::repository;
use jade_protocol::ErrorObject;
use jade_protocol::ProjectRepositories;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionListResult;
use jade_protocol::WorktreeOutput;
use jade_protocol::WorktreeState;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::sleep;

/// The file that the agent writes where it runs.
const NOTE: &str = "note.txt";

/// The command of a person that does what Jade does without one.
const ADD: &str = "git worktree add -b \"$JADE_BRANCH\" \"$JADE_WORKTREE\"";

fn fixture() -> Fixture {
	return Fixture::new(&script());
}

/// An agent that writes [`NOTE`] and repeats what it read.
fn script() -> Value {
	return json!({ "prompt": [{ "processFile": NOTE }, "echo", done("turnEnded")] });
}

/// The folder of the first project, without the symbolic links that git resolves.
fn project(fixture: &Fixture) -> PathBuf {
	return fs::canonicalize(fixture.folder("first")).expect("the folder of the project");
}

/// Where the worktree `branch` of the repository in `folder` goes.
fn place(folder: &Path, branch: &str) -> PathBuf {
	let name = folder.file_name().expect("the repository has a name");

	return folder.with_file_name("Worktrees").join(name).join(branch);
}

fn new(repository: &Path, branch: &str) -> Value {
	return json!({ "type": "new", "repository": repository, "branch": branch });
}

async fn set_command(client: &mut Client, command: Option<&str>) {
	let _: Value = client
		.call_ok("project/set_worktrees", &json!({ "project": "first", "createCommand": command }))
		.await;
}

async fn try_create(client: &mut Client, worktrees: &[Value]) -> Result<Session, ErrorObject> {
	let parameters = json!({ "project": "first", "agent": AGENT, "worktrees": worktrees });
	let session = client.call("session/create", &parameters).await?;

	return Ok(serde_json::from_value(session).expect("the session decodes"));
}

/// Creates a session with `worktrees`, and subscribes to it.
async fn create(client: &mut Client, worktrees: &[Value]) -> SessionIdentifier {
	let session = try_create(client, worktrees).await.expect("the session is created");
	client.subscribe(&session.identifier).await;

	return session.identifier;
}

/// Sends a prompt, and returns what the agent got: the text, and then what Jade says.
async fn ask(client: &mut Client, session: &SessionIdentifier, text: &str) -> Vec<String> {
	client.prompt(session, text).await.expect("the prompt is taken");

	let updates = client.updates_until(ends_turn).await;
	// The replies of an agent count on over its turns.
	let line = (0..2)
		.find_map(|reply| return texts_of(&updates, &format!("reply-{reply}")).pop())
		.expect("the agent repeats the prompt");
	let line: Value = serde_json::from_str(&line).expect("the agent read a line of JSON");

	// The plugin of the tests puts the blocks below each other.
	return line["text"]
		.as_str()
		.expect("a prompt has a text")
		.split("\nJade says: ")
		.map(str::to_owned)
		.collect();
}

async fn details(client: &mut Client, session: &SessionIdentifier) -> Session {
	let listed: SessionListResult = client.call_ok("session/list", &json!({})).await;

	return listed
		.sessions
		.into_iter()
		.find(|listed| return listed.identifier == *session)
		.expect("the session is in the index");
}

/// Waits until no worktree of the session is being made.
async fn settled_details(client: &mut Client, session: &SessionIdentifier) -> Session {
	loop {
		let details = details(client, session).await;

		if details
			.worktrees
			.iter()
			.all(|worktree| return worktree.state != WorktreeState::Making)
		{
			return details;
		}

		// Every call has its limit, and so has the command.
		sleep(Duration::from_millis(10)).await;
	}
}

async fn until_exists(path: &Path) {
	within(async {
		while !path.exists() {
			sleep(Duration::from_millis(5)).await;
		}
	})
	.await;
}

async fn output(client: &mut Client, session: &SessionIdentifier, folder: &Path) -> WorktreeOutput {
	return client
		.call_ok("session/read_worktree_output", &json!({ "session": session, "folder": folder }))
		.await;
}

fn problem_of(error: &ErrorObject) -> &str {
	assert_eq!(error.code, error_code::WORKTREE_NOT_POSSIBLE, "{error:?}");

	return error.data.as_ref().expect("the error has data")["problem"]
		.as_str()
		.expect("a problem");
}

#[tokio::test]
async fn an_agent_runs_inside_of_the_new_worktree_of_its_repository() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let created = try_create(&mut client, &[new(&folder, "fix/one")])
		.await
		.expect("the session is created");
	let session = &created.identifier;
	client.subscribe(session).await;

	let place = place(&folder, "fix/one");
	let [worktree] = created.worktrees.as_slice() else {
		panic!("the session has one worktree: {created:?}");
	};

	assert_eq!(worktree.state, WorktreeState::Making, "the call returned before it was made");
	assert_eq!(Path::new(&worktree.folder), place);
	assert!(worktree.made_by_jade);

	// The prompt waits for the worktree and for the agent.
	assert_eq!(ask(&mut client, session, "Go").await, ["Go"], "its folder says all that it has to know");
	assert!(place.join(NOTE).exists());
	assert!(!folder.join(NOTE).exists());
	assert_eq!(git(&place, &["branch", "--show-current"]), "fix/one");

	let details = details(&mut client, session).await;

	assert_eq!(details.worktrees[0].state, WorktreeState::Ready);
	assert!(!details.worktrees[0].incomplete);
	assert_eq!(details.error, None);
	assert!(output(&mut client, session, &place).await.text.contains("Preparing worktree"));
}

#[tokio::test]
async fn a_project_inside_of_a_repository_runs_at_the_same_place_in_the_worktree() {
	let fixture = fixture();
	let folder = project(&fixture);
	let around = folder.parent().expect("the fixture has a folder").join("around");
	repository(&around);
	fs::remove_dir(&folder).expect("the project moves");
	std::os::unix::fs::symlink(around.join("folder"), &folder).expect("the project is inside of the repository");

	let mut client = fixture.client().await;
	let session = create(&mut client, &[new(&around, "fix")]).await;

	ask(&mut client, &session, "Go").await;

	assert!(place(&around, "fix").join("folder").join(NOTE).exists());
}

#[tokio::test]
async fn the_command_of_the_project_gets_what_it_needs() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let seen = folder.with_file_name("seen");
	let command = format!(
		"printf '%s\\n' \"$PWD\" \"$JADE_REPOSITORY\" \"$JADE_BRANCH\" \"$JADE_BRANCH_EXISTS\" \"$JADE_WORKTREE\" \
		\"$JADE_PROJECT\" > '{}' && {ADD}",
		seen.display()
	);
	set_command(&mut client, Some(&command)).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	ask(&mut client, &session, "Go").await;

	let text = folder.to_str().expect("a path of text");
	let worktree = place(&folder, "fix");
	let expected = [
		text,
		text,
		"fix",
		"false",
		worktree.to_str().expect("a path of text"),
		fixture.folder("first").to_str().expect("a path of text"),
	]
	.join("\n");

	assert_eq!(fs::read_to_string(seen).expect("the command ran").trim_end(), expected);
	assert!(worktree.join(NOTE).exists());
}

#[tokio::test]
async fn a_command_that_fails_shows_why_and_the_next_prompt_tries_again() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	set_command(&mut client, Some("echo looking; echo no room >&2; exit 3")).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	let failed = settled_details(&mut client, &session).await;
	let error = failed.error.expect("the session shows the error");
	let place = place(&folder, "fix");

	assert_eq!(failed.worktrees[0].state, WorktreeState::Failed);
	assert_eq!(
		error.message,
		format!("the worktree {} could not be made: the command ended with the exit code 3", place.display())
	);
	assert_eq!(error.standard_error, ["looking", "no room"]);
	assert_eq!(output(&mut client, &session, &place).await.text, "looking\nno room\n");

	let refused = client.prompt(&session, "Go").await.expect_err("the prompt is refused");
	assert_eq!(refused.code, error_code::SESSION_NOT_OPEN);

	set_command(&mut client, None).await;
	ask(&mut client, &session, "Go").await;

	let ready = details(&mut client, &session).await;

	assert_eq!(ready.error, None);
	assert_eq!(ready.worktrees[0].state, WorktreeState::Ready);
	assert!(!ready.worktrees[0].incomplete, "nothing was left of the first try");
}

#[tokio::test]
async fn a_worktree_that_a_failed_command_left_is_taken_and_everybody_hears_of_it() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	set_command(&mut client, Some(&format!("{ADD} && echo half > \"$JADE_WORKTREE/half\" && exit 1"))).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	let failed = settled_details(&mut client, &session).await;
	assert_eq!(failed.worktrees[0].state, WorktreeState::Failed);

	let read = ask(&mut client, &session, "Go").await;
	let place = place(&folder, "fix");

	assert_eq!(read[0], "Go");
	assert!(read[1].starts_with(&format!("You work in the worktree {}.", place.display())), "{read:?}");
	assert!(details(&mut client, &session).await.worktrees[0].incomplete);
	assert!(place.join("half").exists(), "nothing was taken away");
	assert_eq!(ask(&mut client, &session, "Go on").await, ["Go on"], "the agent hears it once");
}

#[tokio::test]
async fn a_command_that_hangs_ends_at_its_limit() {
	let options = SessionOptions { worktree_limit: Duration::from_millis(500), ..SessionOptions::default() };
	let fixture = Fixture::with_options(&script(), options);
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	set_command(&mut client, Some("echo waiting; sleep 60")).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	let failed = settled_details(&mut client, &session).await;
	let error = failed.error.expect("the session shows the error");

	assert!(error.message.ends_with("the command did not end within 0.5 seconds"), "{error:?}");
	assert_eq!(error.standard_error, ["waiting"]);
}

#[tokio::test]
async fn what_a_command_prints_can_be_read_while_it_runs_and_a_person_can_stop_it() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let started = folder.with_file_name("started");
	set_command(&mut client, Some(&format!("echo waiting; touch '{}'; sleep 60", started.display()))).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	let place = place(&folder, "fix");
	until_exists(&started).await;

	assert_eq!(fixture.sessions.work().starting, 1, "a host that is about to stop waits for it");

	while output(&mut client, &session, &place).await.text != "waiting\n" {
		sleep(Duration::from_millis(5)).await;
	}

	let _: Value = client.call_ok("session/cancel", &json!({ "session": session })).await;
	let stopped = settled_details(&mut client, &session).await;

	assert!(stopped.error.expect("the session shows it").message.ends_with("it was stopped"));
	assert_eq!(stopped.worktrees[0].state, WorktreeState::Failed);
	assert!(!fixture.sessions.has_agent(&session));
}

#[tokio::test]
async fn a_session_that_is_settled_before_its_worktree_is_made_gets_no_agent() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let started = folder.with_file_name("started");
	set_command(&mut client, Some(&format!("touch '{}'; sleep 60", started.display()))).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	until_exists(&started).await;
	let _: Value = client.call_ok("session/settle", &json!({ "session": session })).await;

	let settled = settled_details(&mut client, &session).await;

	assert_eq!(settled.worktrees[0].state, WorktreeState::Failed);
	assert!(!fixture.sessions.has_agent(&session));
}

#[tokio::test]
async fn of_seven_repositories_only_the_marked_ones_get_a_worktree() {
	let fixture = fixture();
	let folder = project(&fixture);
	let names = ["actions", "application", "database", "documentation", "host", "nix", "plugins"];

	for name in names {
		repository(&folder.join(name));
	}

	let mut client = fixture.client().await;
	let marked = [new(&folder.join("host"), "fix"), new(&folder.join("plugins"), "fix")];
	let session = create(&mut client, &marked).await;
	let read = ask(&mut client, &session, "Go").await;

	assert!(folder.join(NOTE).exists(), "the agent stays in the folder of the project");
	assert_eq!(read.len(), 2);

	for name in names {
		let is_marked = ["host", "plugins"].contains(&name);
		let place = place(&folder.join(name), "fix");

		assert_eq!(place.exists(), is_marked, "{name}");
		assert_eq!(read[1].contains(&format!("{}, on the branch fix", place.display())), is_marked, "{name}: {read:?}");
	}

	assert_eq!(ask(&mut client, &session, "Go on").await, ["Go on"], "the agent hears it once");
}

#[tokio::test]
async fn when_one_of_two_fails_the_next_prompt_makes_only_that_one() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder.join("host"));
	repository(&folder.join("plugins"));

	let mut client = fixture.client().await;
	let runs = folder.with_file_name("runs");
	let command = |fails: &str| {
		return format!("echo \"$JADE_REPOSITORY\" >> '{}'; {fails}{ADD}", runs.display());
	};
	set_command(&mut client, Some(&command("case \"$JADE_REPOSITORY\" in */plugins) exit 1;; esac; "))).await;

	let session = create(&mut client, &[new(&folder.join("host"), "fix"), new(&folder.join("plugins"), "fix")]).await;
	let failed = settled_details(&mut client, &session).await;
	let states: Vec<_> = failed.worktrees.iter().map(|worktree| return worktree.state.clone()).collect();

	assert_eq!(states, [WorktreeState::Ready, WorktreeState::Failed]);

	set_command(&mut client, Some(&command(""))).await;
	ask(&mut client, &session, "Go").await;

	let runs = fs::read_to_string(runs).expect("the command ran");
	let repositories: Vec<_> = runs
		.lines()
		.map(|line| return line.rsplit('/').next().unwrap_or_default())
		.collect();

	assert_eq!(repositories, ["host", "plugins", "plugins"]);
}

#[tokio::test]
async fn a_branch_that_exists_goes_on_in_the_worktree() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);
	git(&folder, &["switch", "--quiet", "--create", "fix"]);
	fs::write(folder.join("work.txt"), "work").expect("the work of before");
	git(&folder, &["add", "."]);
	git(&folder, &["commit", "--quiet", "--message", "Work"]);
	git(&folder, &["switch", "--quiet", "main"]);

	let mut client = fixture.client().await;
	let session = create(&mut client, &[new(&folder, "fix")]).await;
	ask(&mut client, &session, "Go").await;

	assert!(place(&folder, "fix").join("work.txt").exists());

	// The command of a person hears of it.
	git(&folder, &["branch", "other"]);
	let command = "[ \"$JADE_BRANCH_EXISTS\" = true ] && git worktree add \"$JADE_WORKTREE\" \"$JADE_BRANCH\"";
	set_command(&mut client, Some(command)).await;

	let session = create(&mut client, &[new(&folder, "other")]).await;
	let made = settled_details(&mut client, &session).await;

	assert_eq!(made.worktrees[0].state, WorktreeState::Ready, "{made:?}");
}

#[tokio::test]
async fn a_session_takes_a_worktree_that_is_there() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let there = folder.with_file_name("elsewhere");
	git(&folder, &["worktree", "add", "--quiet", "--detach", there.to_str().expect("a path of text")]);

	let mut client = fixture.client().await;
	let choice = json!({ "type": "existing", "folder": there });
	let created = try_create(&mut client, &[choice]).await.expect("the session is created");
	client.subscribe(&created.identifier).await;

	assert_eq!(created.worktrees[0].state, WorktreeState::Ready);
	assert_eq!(created.worktrees[0].branch, None);
	assert!(!created.worktrees[0].made_by_jade);
	assert!(fixture.sessions.has_agent(&created.identifier), "nothing had to be made first");

	ask(&mut client, &created.identifier, "Go").await;
	assert!(there.join(NOTE).exists());
}

#[tokio::test]
async fn a_worktree_that_is_not_possible_makes_no_session() {
	let fixture = fixture();
	let folder = project(&fixture);
	let [host, empty, plain] = ["host", "empty", "plain"].map(|name| return folder.join(name));
	let outside = folder.with_file_name("outside");

	repository(&host);
	repository(&outside);
	empty_repository(&empty);
	fs::create_dir(&plain).expect("a folder that is no repository");
	fs::create_dir_all(place(&host, "taken").join("something")).expect("something at the place");
	git(&host, &["worktree", "add", "--quiet", "-b", "used", folder.join("used").to_str().expect("a path of text")]);
	git(&host, &["worktree", "add", "--quiet", "-b", "around", place(&host, "up").to_str().expect("a path of text")]);

	let existing = |folder: &Path| return json!({ "type": "existing", "folder": folder });

	let cases = [
		(vec![new(&plain, "fix")], "notARepository"),
		(vec![new(&host.join("folder"), "fix")], "notARepository"),
		(vec![new(Path::new("host"), "fix")], "notARepository"),
		(vec![new(&outside, "fix")], "outsideProject"),
		(vec![new(&empty, "fix")], "noCommit"),
		(vec![new(&host, "used")], "branchInUse"),
		(vec![new(&host, "main")], "branchInUse"),
		(vec![new(&host, "taken")], "placeTaken"),
		(vec![new(&host, "up/inside")], "placeTaken"),
		(vec![new(&host, "../../fix")], "branchInvalid"),
		(vec![new(&host, "-fix")], "branchInvalid"),
		(vec![new(&host, "HEAD")], "branchInvalid"),
		(vec![new(&host, "@{-1}")], "branchInvalid"),
		(vec![new(&host, "")], "branchInvalid"),
		(vec![new(&host, "one"), new(&host, "two")], "repositoryRepeated"),
		(vec![new(&host, "one"), existing(&folder.join("used"))], "repositoryRepeated"),
		(vec![existing(&host)], "notAWorktree"),
		(vec![existing(&plain)], "notAWorktree"),
		(vec![json!({ "type": "copy" })], "choiceUnknown"),
	];

	let mut client = fixture.client().await;

	for (worktrees, problem) in cases {
		let error = try_create(&mut client, &worktrees).await.expect_err(problem);

		assert_eq!(problem_of(&error), problem, "{worktrees:?}");
	}

	let without_project = json!({ "agent": AGENT, "worktrees": [new(&host, "fix")] });
	let error = client
		.call("session/create", &without_project)
		.await
		.expect_err("there is no project");
	let listed: SessionListResult = client.call_ok("session/list", &json!({})).await;

	assert_eq!(problem_of(&error), "noProject");
	assert_eq!(listed.sessions, []);
	assert!(!place(&host, "one").exists());
}

/// A plugin that knows repositories. It answers what the file `answer` of the project says,
/// or as it is asked.
const KNOWS_REPOSITORIES: &str = r#"
import { answerCheck, answerList, fail } from "jade:host/worktrees";

export const agents = { detect: () => { throw new Error("there is no agent"); } };

export const worktreeEvents = {
	onList: ({ number, folder }) => {
		if (folder.endsWith("/second")) return fail(number, "git is not there");

		const worktrees = ["one", "two"].map((branch) => ({
			folder: folder + "/../Worktrees/first/" + branch, branch, sessions: ["made-up"],
		}));

		answerList(number, JSON.stringify({ repositories: [
			{ folder, branch: "main", hasProject: true, worktreesFolder: "/made/up", worktrees },
		] }));
	},
	onCheck: ({ number }) => answerCheck(number, JSON.stringify({ holds: [] })),
};
"#;

const KNOWS_REPOSITORIES_MANIFEST: &str = r#"
identifier = "repositories"
name = "Repositories"
version = "0.1.0"
host_api_version = "0.7.3"
exports = ["worktree-events"]
server = "server.js"
"#;

#[tokio::test]
async fn a_plugin_lists_the_repositories_and_the_host_says_who_works_there() {
	let mut fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let parameters = json!({ "project": "first" });
	let mut client = fixture.client().await;
	let nobody = client
		.call("project/list_repositories", &parameters)
		.await
		.expect_err("no plugin knows them");
	assert_eq!(nobody.code, error_code::REPOSITORIES_NOT_KNOWN);
	drop(client);

	fixture
		.add_plugin("repositories", KNOWS_REPOSITORIES_MANIFEST, KNOWS_REPOSITORIES)
		.await;

	let mut client = fixture.client().await;
	let working = create(&mut client, &[new(&folder, "one")]).await;
	let settled = create(&mut client, &[new(&folder, "two")]).await;

	ask(&mut client, &working, "Go").await;
	settled_details(&mut client, &settled).await;
	let _: Value = client.call_ok("session/settle", &json!({ "session": settled })).await;

	let listed: ProjectRepositories = client.call_ok("project/list_repositories", &parameters).await;
	let [listed] = listed.repositories.as_slice() else {
		panic!("the plugin has one repository: {listed:?}");
	};

	let place = place(&fixture.folder("first"), "one");

	assert_eq!(Path::new(&listed.worktrees_folder).join("one"), place, "the host says where new ones go");
	assert!(listed.has_project);
	assert_eq!(listed.worktrees[0].sessions, [working]);
	assert_eq!(listed.worktrees[1].sessions, [], "a settled session does not work there");

	let failed = client
		.call("project/list_repositories", &json!({ "project": "second" }))
		.await
		.expect_err("the plugin has no answer");

	assert_eq!(failed.code, error_code::VIEW_FAILED);
	assert!(failed.message.contains("git is not there"), "{failed:?}");

	let _: Value = client
		.call_ok("plugin/switch", &json!({ "plugin": "repositories", "enabled": false }))
		.await;
	let off = client
		.call("project/list_repositories", &parameters)
		.await
		.expect_err("the plugin is off");

	assert_eq!(off.code, error_code::REPOSITORIES_NOT_KNOWN);
}

/// Both find the place free when they start, and only one makes the worktree.
#[tokio::test]
async fn two_sessions_do_not_take_each_others_worktree() {
	let fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let go = folder.with_file_name("go");
	let command = format!("while [ ! -e '{}' ]; do sleep 0.01; done; {ADD}", go.display());
	set_command(&mut client, Some(&command)).await;

	let first = create(&mut client, &[new(&folder, "fix")]).await;

	within(async {
		// The command of the first one runs once its output can be read.
		while fixture.sessions.work().starting == 0 {
			sleep(Duration::from_millis(5)).await;
		}
	})
	.await;

	let second = create(&mut client, &[new(&folder, "fix")]).await;
	sleep(Duration::from_millis(200)).await;
	fs::write(&go, "").expect("the command goes on");

	let states = [
		settled_details(&mut client, &first).await.worktrees[0].state.clone(),
		settled_details(&mut client, &second).await.worktrees[0].state.clone(),
	];

	assert_eq!(states, [WorktreeState::Ready, WorktreeState::Failed]);

	let again = client.prompt(&second, "Go").await.expect_err("it stays refused");
	assert_eq!(again.code, error_code::SESSION_NOT_OPEN);
}

#[tokio::test]
async fn a_host_that_stops_ends_the_command_and_the_next_one_goes_on() {
	let mut fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let started = folder.with_file_name("started");
	set_command(&mut client, Some(&format!("touch '{}'; sleep 60", started.display()))).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	until_exists(&started).await;
	drop(client);
	within(fixture.restart()).await;

	let mut client = fixture.client().await;
	client.subscribe(&session).await;
	let interrupted = details(&mut client, &session).await;

	assert_eq!(interrupted.worktrees[0].state, WorktreeState::Failed, "nothing runs by itself");
	assert!(
		interrupted
			.error
			.expect("the session says so")
			.message
			.starts_with("the host stopped before")
	);

	set_command(&mut client, None).await;
	ask(&mut client, &session, "Go").await;

	assert!(!details(&mut client, &session).await.worktrees[0].incomplete, "the command had left nothing");
}

/// The host is killed after git made the worktree and before the command ended.
#[tokio::test]
async fn a_worktree_from_before_a_crash_is_taken_and_not_made_twice() {
	let mut fixture = fixture();
	let folder = project(&fixture);
	repository(&folder);

	let mut client = fixture.client().await;
	let made = folder.with_file_name("made");
	set_command(&mut client, Some(&format!("{ADD} && touch '{}' && sleep 60", made.display()))).await;

	let session = create(&mut client, &[new(&folder, "fix")]).await;
	until_exists(&made).await;
	drop(client);

	let before = fixture.crash_and_restart().await;
	let mut client = fixture.client().await;
	client.subscribe(&session).await;

	let read = ask(&mut client, &session, "Go").await;

	assert!(read[1].contains("may not have finished"), "{read:?}");
	assert!(details(&mut client, &session).await.worktrees[0].incomplete);
	assert!(place(&folder, "fix").join(NOTE).exists());

	within(before.shutdown()).await;
}
