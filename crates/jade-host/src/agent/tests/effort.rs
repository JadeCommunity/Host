//! A model that a person picks together with its effort (T-0237).

use super::script::done;
use super::script::ends_turn;
use super::script::print;
use super::support::Client;
use super::support::Fixture;
use crate::agent::SessionOptions;
use crate::test_support::within;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ErrorObject;
use jade_protocol::SessionIdentifier;
use jade_protocol::Update;
use jade_protocol::error_code;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::iter;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

/// The options of a session that runs on `model`. Only `large` has levels of effort,
/// and shows the one that `effort` names.
fn options(model: &str, effort: Option<&str>) -> Value {
	let choices = |values: &[&str]| {
		return values
			.iter()
			.map(|value| return json!({ "value": value, "name": value }))
			.collect::<Vec<_>>();
	};

	let select = |option: &str, category: &str, current: &str, values: &[&str]| {
		let control = json!({ "type": "select", "currentValue": current, "choices": choices(values) });

		return json!({ "identifier": option, "name": option, "category": category, "control": control });
	};

	let mut options = vec![select("model", "model", model, &["small", "large"])];
	options.extend(effort.map(|effort| return select("effort", "thinkingLevel", effort, &["low", "high"])));

	return print(&json!({
		"type": "update",
		"update": { "kind": "session/configurationOptions", "configurationOptions": options },
	}));
}

/// The model and the effort that `update` shows, when it gives the options.
fn shown_in(update: &Update) -> Option<Vec<String>> {
	let Update::SessionConfigurationOptions(options) = update else {
		return None;
	};

	let values = options.configuration_options.iter().filter_map(|option| {
		return match &option.control {
			ConfigurationOptionControl::Select(select) => Some(select.current_value.clone()),
			_ => None,
		};
	});

	return Some(values.collect());
}

/// What an agent does with a pick, and the lines that it got.
struct Picking {
	fixture: Fixture,
	session: SessionIdentifier,
	client: Client,
	folder: TempDir,
}

impl Picking {
	/// A session on `small`, whose agent takes the steps of `script` after it kept the
	/// line that it read.
	async fn new(script: Value, limits: SessionOptions) -> Self {
		let folder = tempfile::tempdir().expect("a folder for the lines of the agent");
		let kept = json!({ "keep": folder.path().join("lines") });
		let mut whole = json!({ "start": [options("small", None)], "prompt": [kept, done("turnEnded")] });

		for (kind, steps) in script.as_object().expect("a script") {
			let steps = steps.as_array().expect("steps");

			whole[kind] = iter::once(&kept).chain(steps).cloned().collect();
		}

		let fixture = Fixture::with_options(&whole, limits);
		let mut client = fixture.client().await;
		let session = client.create("first").await.identifier;

		client.updates_until(|update| return shown_in(update).is_some()).await;

		return Self { fixture, session, client, folder };
	}

	/// Picks `large` with `high` as another client than the one that writes.
	async fn pick(&self) -> Result<Value, ErrorObject> {
		return pick(self.fixture.client().await, &self.session, "model", "large").await;
	}

	fn file(&self) -> PathBuf {
		return self.folder.path().join("lines");
	}

	/// What the agent got after its start: the value of each option, and each prompt.
	fn lines(&self) -> Vec<String> {
		return fs::read_to_string(self.file())
			.unwrap_or_default()
			.lines()
			.map(|line| {
				let line: Value = serde_json::from_str(line).expect("a line of the plugin");

				return line["value"]["value"].as_str().unwrap_or("prompt").to_owned();
			})
			.collect();
	}

	/// Waits until the agent got `count` lines.
	async fn until_lines(&self, count: usize) {
		within(async {
			while self.lines().len() < count {
				tokio::time::sleep(Duration::from_millis(5)).await;
			}
		})
		.await;
	}

	/// Sends a prompt, and waits for the end of its turn.
	async fn finish_prompt(&mut self) {
		self.client.prompt(&self.session, "hello").await.expect("the prompt is sent");
		self.client.updates_until(ends_turn).await;
	}

	/// What the options of the session show now, for a client that comes.
	async fn shown(&self) -> Vec<String> {
		let mut client = self.fixture.client().await;
		client.subscribe_from(&format!("session/{}", self.session), None).await;

		let snapshot = client.next_update().await;
		let snapshot = serde_json::to_value(snapshot).expect("the snapshot encodes");

		return snapshot["configurationOptions"]
			.as_array()
			.expect("the options")
			.iter()
			.map(|option| return option["control"]["currentValue"].as_str().expect("a value").to_owned())
			.collect();
	}
}

async fn pick(
	mut client: Client,
	session: &SessionIdentifier,
	option: &str,
	value: &str,
) -> Result<Value, ErrorObject> {
	let value = json!({ "type": "select", "value": value });
	let parameters = json!({ "session": session, "option": option, "value": value, "effort": "high" });

	return client.call("session/set_config_option", &parameters).await;
}

fn code(result: Result<Value, ErrorObject>) -> i64 {
	return result.expect_err("the pick fails").code;
}

fn limit(milliseconds: u64) -> SessionOptions {
	return SessionOptions { effort_limit: Duration::from_millis(milliseconds), ..SessionOptions::default() };
}

/// The host doubts for a shorter time than in use.
fn quick() -> SessionOptions {
	return SessionOptions { effort_doubt: Duration::from_millis(200), ..SessionOptions::default() };
}

/// An agent that takes its time for each change, and takes both.
fn slow() -> Value {
	return json!({
		"configure:model": [{ "sleep": 150 }, options("large", Some("low"))],
		"configure:effort": [{ "sleep": 150 }, options("large", Some("high"))],
	});
}

#[tokio::test]
async fn a_prompt_right_after_a_pick_runs_with_its_model_and_its_effort() {
	let mut picking = Picking::new(slow(), SessionOptions::default()).await;
	let mut writer = picking.fixture.client().await;

	let (picked, sent) = tokio::join!(picking.pick(), async {
		picking.until_lines(1).await;

		return writer.prompt(&picking.session, "hello").await;
	});

	picked.expect("the agent runs with both");
	assert_eq!(sent.expect("the prompt is sent").get("queued"), None);
	picking.client.updates_until(ends_turn).await;

	assert_eq!(picking.lines(), ["large", "high", "prompt"]);
	assert_eq!(picking.shown().await, ["large", "high"]);
}

/// The agent reads nothing while its turn runs, so it hears of the pick after the turn.
#[tokio::test]
async fn a_prompt_of_the_queue_waits_for_a_pick_that_the_agent_takes_after_its_turn() {
	let mut script = slow();
	script["prompt"] = json!([{ "sleep": 400 }, done("turnEnded")]);

	// Shorter than the turn, because the time of an agent that works does not count.
	let mut picking = Picking::new(script, limit(350)).await;

	picking.client.prompt(&picking.session, "first").await.expect("the turn starts");
	picking.until_lines(1).await;

	let mut writer = picking.fixture.client().await;
	let (picked, sent) = tokio::join!(picking.pick(), writer.prompt(&picking.session, "second"));

	picked.expect("the agent runs with both");
	assert_eq!(sent.expect("the prompt waits")["queued"], json!(true));

	picking.client.updates_until(ends_turn).await;
	picking.client.updates_until(ends_turn).await;
	assert_eq!(picking.lines(), ["prompt", "large", "high", "prompt"]);
}

#[tokio::test]
async fn a_pick_during_a_turn_is_over_before_the_turn_when_the_agent_takes_it_then() {
	let script = json!({
		"prompt": [],
		"configure:model": [options("large", Some("low"))],
		"configure:effort": [options("large", Some("high"))],
	});
	let mut picking = Picking::new(script, SessionOptions::default()).await;

	picking.client.prompt(&picking.session, "first").await.expect("the turn starts");
	picking.pick().await.expect("the agent runs with both");

	assert_eq!(picking.lines(), ["prompt", "large", "high"]);
}

#[tokio::test]
async fn an_effort_that_the_model_does_not_have_is_an_error_and_the_model_stays() {
	let script = json!({ "configure:model": [options("large", None)] });
	let mut picking = Picking::new(script, quick()).await;

	assert_eq!(code(picking.pick().await), error_code::EFFORT_NOT_SET);
	assert_eq!(picking.shown().await, ["large"]);

	picking.finish_prompt().await;
	assert_eq!(picking.lines(), ["large", "prompt"]);
}

#[tokio::test]
async fn an_effort_that_the_agent_refuses_is_an_error_and_the_model_stays() {
	let script = json!({
		"configure:model": [options("large", Some("low"))],
		"configure:effort": [options("large", Some("low"))],
	});
	let mut picking = Picking::new(script, quick()).await;

	assert_eq!(code(picking.pick().await), error_code::EFFORT_NOT_SET);
	assert_eq!(picking.shown().await, ["large", "low"]);

	picking.finish_prompt().await;
	assert_eq!(picking.lines(), ["large", "high", "prompt"]);
}

/// Pi tells a change of the level before that of the model, and then the levels of the
/// model that it had.
#[tokio::test]
async fn options_that_come_in_between_do_not_end_a_pick() {
	let between = json!({ "sleep": 50 });
	let script = json!({
		"configure:model":
			[options("small", None), between, options("large", None), between, options("large", Some("low"))],
		"configure:effort": [options("large", Some("low")), between, options("large", Some("high"))],
	});
	let picking = Picking::new(script, SessionOptions::default()).await;

	picking.pick().await.expect("the agent runs with both");
	assert_eq!(picking.shown().await, ["large", "high"]);
}

#[tokio::test]
async fn an_agent_that_says_nothing_about_the_effort_holds_no_prompt_for_longer_than_the_limit() {
	let script = json!({ "configure:model": [options("large", Some("low"))], "configure:effort": [] });
	let mut picking = Picking::new(script, limit(300)).await;
	let mut writer = picking.fixture.client().await;

	let (picked, sent) = tokio::join!(picking.pick(), async {
		picking.until_lines(2).await;

		return writer.prompt(&picking.session, "hello").await;
	});

	assert_eq!(code(picked), error_code::EFFORT_NOT_SET);
	sent.expect("the prompt is sent");
	picking.client.updates_until(ends_turn).await;
	assert_eq!(picking.lines(), ["large", "high", "prompt"]);
}

#[tokio::test]
async fn an_agent_that_dies_before_the_effort_comes_back_with_what_the_session_shows() {
	let script = json!({
		"configure:model": [options("large", Some("low"))],
		"configure:effort": [{ "exit": 3 }],
	});
	let mut picking = Picking::new(script, SessionOptions::default()).await;

	assert_eq!(code(picking.pick().await), error_code::SESSION_NOT_OPEN);
	assert_eq!(picking.shown().await, ["large", "low"]);

	let kept = json!({ "keep": picking.file() });

	picking
		.fixture
		.write_script(&json!({ "configure": [kept], "prompt": [kept, done("turnEnded")] }));
	picking.finish_prompt().await;

	assert_eq!(picking.lines(), ["large", "high", "large", "low", "prompt"]);
}

/// The agent that starts repeats the options that the session showed before. That is no
/// refusal of the pick that started it.
#[tokio::test]
async fn a_pick_starts_the_agent_of_a_session_and_sets_both() {
	let mut picking = Picking::new(slow(), SessionOptions::default()).await;

	picking.fixture.restart().await;
	picking.pick().await.expect("the agent runs with both");

	assert_eq!(picking.shown().await, ["large", "high"]);
}

#[tokio::test]
async fn a_later_pick_takes_the_place_of_one_that_waits() {
	let script = json!({ "configure:model": [] });
	let picking = Picking::new(script, SessionOptions::default()).await;

	let (first, second) = tokio::join!(picking.pick(), async {
		picking.until_lines(1).await;

		let parameters =
			json!({ "session": picking.session, "option": "model", "value": { "type": "select", "value": "small" } });

		return picking
			.fixture
			.client()
			.await
			.call("session/set_config_option", &parameters)
			.await;
	});

	first.expect("nobody waits for the effort of the first one any more");
	second.expect("the second one is asked");
	picking.until_lines(2).await;
	assert_eq!(picking.lines(), ["large", "small"]);
}

#[tokio::test]
async fn an_effort_goes_only_with_a_model() {
	let script = json!({
		"configure:model": [options("large", Some("low"))],
		"configure:effort": [options("large", Some("high"))],
	});
	let picking = Picking::new(script, SessionOptions::default()).await;

	picking.pick().await.expect("the agent runs with both");

	let client = picking.fixture.client().await;

	assert_eq!(
		code(pick(client, &picking.session, "effort", "low").await),
		error_code::CONFIGURATION_OPTION_VALUE_INVALID
	);
}
