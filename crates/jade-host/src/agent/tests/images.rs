//! Prompts with images (T-0022).

use super::pictures::image;
use super::pictures::jpeg;
use super::pictures::png;
use super::pictures::text;
use super::script::done;
use super::script::ends_turn;
use super::script::error_of;
use super::script::print;
use super::script::texts_of;
use super::support::AGENT;
use super::support::Client;
use super::support::Fixture;
use crate::session_store::DATABASE_FILE_NAME;
use jade_protocol::ContentBlock;
use jade_protocol::ErrorObject;
use jade_protocol::ImageContent;
use jade_protocol::ImageMediaType;
use jade_protocol::MAXIMUM_IMAGE_LENGTH;
use jade_protocol::MessageRole;
use jade_protocol::PromptImage;
use jade_protocol::Session;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionSnapshot;
use jade_protocol::TranscriptEntry;
use jade_protocol::Update;
use jade_protocol::error_code;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;

const PNG: &str = "image/png";

/// Prints the options of the session, on `model`. The model `large` takes PNG
/// and JPEG, and `small` takes no images.
fn options(model: &str) -> Value {
	return print(&json!({ "type": "options", "model": model, "images": support() }));
}

fn support() -> Value {
	return json!({ "mediaTypes": [PNG, "image/jpeg"] });
}

/// The steps of an agent that answers a prompt with the line that it read.
fn echoes() -> Value {
	return json!(["echo", done("turnEnded")]);
}

/// Whether `update` gives the options of the session, on `model`.
fn runs_on(update: &Update, model: &str) -> bool {
	return matches!(
		update,
		Update::SessionConfigurationOptions(options)
			if jade_protocol::current_model(&options.configuration_options) == Some(model)
	);
}

/// A session whose agent said that it runs on `model`, and answers a prompt with
/// the line that it read.
async fn session_on(model: &str) -> (Fixture, Client, SessionIdentifier) {
	let fixture = Fixture::new(&json!({ "start": [options(model)], "prompt": echoes() }));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client.updates_until(|update| return runs_on(update, model)).await;

	return (fixture, client, session);
}

async fn prompt(client: &mut Client, session: &SessionIdentifier, blocks: &[Value]) -> Result<Value, ErrorObject> {
	return client
		.call("session/prompt", &json!({ "session": session, "prompt": blocks }))
		.await;
}

/// Sends `blocks`, and returns the updates of the turn.
async fn turn(client: &mut Client, session: &SessionIdentifier, blocks: &[Value]) -> Vec<Update> {
	prompt(client, session, blocks).await.expect("the host takes the prompt");

	return client.updates_until(ends_turn).await;
}

/// The blocks of the message of the person in `updates`.
fn prompt_of(updates: &[Update]) -> Vec<ContentBlock> {
	return updates
		.iter()
		.find_map(|update| {
			return match update {
				Update::SessionMessage(message) if message.role == MessageRole::User => message.content.clone(),
				_ => None,
			};
		})
		.expect("the transcript has the prompt");
}

/// The blocks of the prompt that the agent read, from its reply `reply`.
fn read_by_agent(updates: &[Update], reply: &str) -> Value {
	let line = texts_of(updates, reply).pop().expect("the agent echoed the prompt");
	let mut line: Value = serde_json::from_str(&line).expect("the agent read a line of JSON");

	return line["content"].take();
}

fn only_image(content: &[ContentBlock]) -> &ImageContent {
	let [ContentBlock::Image(image)] = content else {
		panic!("the message has more than an image: {content:?}");
	};

	return image;
}

async fn read(
	client: &mut Client,
	session: &SessionIdentifier,
	image: &ImageContent,
) -> Result<PromptImage, ErrorObject> {
	let result = client
		.call("session/read_image", &json!({ "session": session, "image": image.image }))
		.await?;

	return Ok(serde_json::from_value(result).expect("the image decodes"));
}

async fn snapshot(client: &mut Client, session: &SessionIdentifier) -> SessionSnapshot {
	client.subscribe_from(&format!("session/{session}"), None).await;

	loop {
		if let Update::SessionSnapshot(snapshot) = client.next_update().await {
			return *snapshot;
		}
	}
}

/// How many images the database has.
fn stored_images(fixture: &Fixture) -> u64 {
	return Connection::open(fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
		.expect("the database opens")
		.query_row("SELECT count(*) FROM images", [], |row| return row.get(0))
		.expect("the images are counted");
}

fn reason(error: &ErrorObject) -> &str {
	return error
		.data
		.as_ref()
		.and_then(|data| return data["reason"].as_str())
		.expect("the error has a reason");
}

#[tokio::test]
async fn an_image_reaches_the_agent_between_the_texts_of_the_person() {
	let (_fixture, mut client, session) = session_on("large").await;
	let bytes = png(30, 20, 100);
	let blocks = [text("Before"), image(PNG, &bytes), text("After")];

	let updates = turn(&mut client, &session, &blocks).await;
	let content = prompt_of(&updates);

	let [ContentBlock::Text(before), ContentBlock::Image(shown), ContentBlock::Text(after)] = content.as_slice() else {
		panic!("the transcript has other blocks: {content:?}");
	};

	assert_eq!(read_by_agent(&updates, "reply-0"), json!(blocks));
	assert_eq!([before.text.as_str(), after.text.as_str()], ["Before", "After"]);
	assert_eq!((shown.width, shown.height, shown.length), (30, 20, bytes.len()));
	assert_eq!(shown.media_type, ImageMediaType::Png);

	let read = read(&mut client, &session, shown).await.expect("the host has the image");

	assert_eq!(json!({ "type": "image", "mediaType": read.media_type, "data": read.data }), blocks[1]);
}

#[tokio::test]
async fn a_prompt_can_be_only_an_image_and_the_next_text_titles_its_session() {
	let (fixture, mut client, session) = session_on("large").await;
	let title = || return fixture.sessions.session(&session).expect("the session exists").title;

	let updates = turn(&mut client, &session, &[image(PNG, &png(1, 1, 0))]).await;
	let first = title();

	turn(&mut client, &session, &[text("Fix the list")]).await;
	let second = title();

	turn(&mut client, &session, &[text("Now the header")]).await;

	only_image(&prompt_of(&updates));
	assert_eq!(first.as_deref(), Some("Image"));
	assert_eq!(second.as_deref(), Some("Fix the list"));
	assert_eq!(title(), second);
}

#[tokio::test]
async fn an_image_that_the_host_does_not_take_fails_the_whole_prompt() {
	let (fixture, mut client, session) = session_on("large").await;
	let taken = image(PNG, &png(1, 1, 0));
	let too_large = MAXIMUM_IMAGE_LENGTH + 1;
	let padding = too_large - png(1, 1, 0).len();

	let cases = [
		(
			image("image/gif", b"GIF89a"),
			error_code::IMAGE_TYPE_NOT_TAKEN,
			json!({
				"reason": "imageTypeNotTaken",
				"position": 2,
				"mediaType": "image/gif",
				"mediaTypes": [PNG, "image/jpeg"],
			}),
		),
		(
			image(PNG, &png(1, 1, padding)),
			error_code::IMAGE_TOO_LARGE,
			json!({
				"reason": "imageTooLarge",
				"position": 2,
				"length": too_large,
				"maximum": MAXIMUM_IMAGE_LENGTH,
			}),
		),
		(
			image(PNG, &jpeg(1, 1, None)),
			error_code::IMAGE_INVALID,
			json!({ "reason": "imageInvalid", "position": 2, "mediaType": PNG }),
		),
	];

	for (refused, code, data) in cases {
		let error = prompt(&mut client, &session, &[text("Look"), taken.clone(), refused])
			.await
			.expect_err("the host refuses the image");

		assert_eq!((error.code, error.data), (code, Some(data)));
	}

	assert_eq!(stored_images(&fixture), 0);

	let updates = turn(&mut client, &session, &[text("Go on")]).await;
	let transcript = snapshot(&mut client, &session).await.transcript;

	assert_eq!(texts_of(&updates, "reply-0").len(), 1, "the agent reads no other prompt first");
	assert_eq!(transcript.len(), 2, "the transcript has the prompt and its answer: {transcript:?}");
}

#[tokio::test]
async fn blocks_that_are_too_long_together_fail_the_prompt() {
	let (fixture, mut client, session) = session_on("large").await;
	let half = image(PNG, &png(1, 1, 5 * 1024 * 1024));

	let error = prompt(&mut client, &session, &[half.clone(), half.clone()])
		.await
		.expect_err("the prompt is too long");

	assert_eq!(error.code, error_code::PROMPT_TOO_LARGE);
	assert_eq!(reason(&error), "promptTooLarge");
	assert_eq!(stored_images(&fixture), 0);

	turn(&mut client, &session, &[half]).await;
}

#[tokio::test]
async fn a_model_that_takes_no_images_refuses_the_prompt_before_its_agent_starts() {
	let (mut fixture, client, session) = session_on("small").await;
	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;

	let error = prompt(&mut client, &session, &[text("Look"), image(PNG, &png(1, 1, 0))])
		.await
		.expect_err("the model takes no images");

	assert_eq!(error.code, error_code::IMAGES_NOT_TAKEN);
	assert_eq!(error.data, Some(json!({ "reason": "imagesNotTaken", "agent": AGENT, "model": "small" })));
	assert!(!fixture.sessions.has_agent(&session));
}

#[tokio::test]
async fn an_agent_that_did_not_say_its_model_takes_no_images() {
	let fixture = Fixture::new(&json!({ "prompt": echoes() }));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	let error = prompt(&mut client, &session, &[image(PNG, &png(1, 1, 0))])
		.await
		.expect_err("nothing says that the agent takes images");

	assert_eq!(error.data, Some(json!({ "reason": "imagesNotTaken", "agent": AGENT })));
}

#[tokio::test]
async fn the_list_of_agents_says_which_images_the_picked_model_takes_before_the_agent_does() {
	let models = json!({
		"type": "models",
		"models": [{ "value": "large", "name": "Large", "images": support() }, { "value": "small", "name": "Small" }],
	});

	let fixture = Fixture::new(&json!({ "models": [print(&models)], "prompt": echoes() }));
	let mut client = fixture.client().await;

	client.subscribe_from("agents", Some(0)).await;
	fixture.statuses.refresh().await;

	let listed = client
		.updates_until(|update| return matches!(update, Update::Agent(agent) if !agent.models.is_empty()))
		.await;

	let Some(Update::Agent(agent)) = listed.last() else {
		panic!("the last update has the models");
	};

	assert_eq!(json!(agent.models), models["models"]);

	let mut created = Vec::new();

	for model in ["large", "small"] {
		let parameters = json!({ "project": "first", "agent": AGENT, "model": { "model": model } });
		let session: Session = client.call_ok("session/create", &parameters).await;

		created.push(prompt(&mut client, &session.identifier, &[image(PNG, &png(1, 1, 0))]).await);
	}

	let [large, small] = created.as_slice() else {
		panic!("two sessions were created");
	};

	assert!(large.is_ok(), "{large:?}");
	assert_eq!(small.as_ref().expect_err("the model takes no images").code, error_code::IMAGES_NOT_TAKEN);
}

/// Asks the agent of `session` to change its model, and returns once the driver
/// told it.
async fn change_model(client: &mut Client, session: &SessionIdentifier, model: &str) {
	let change = json!({ "session": session, "option": "model", "value": { "type": "select", "value": model } });

	client
		.call("session/set_config_option", &change)
		.await
		.expect("the option changes");
}

#[tokio::test]
async fn a_prompt_after_a_change_of_the_model_is_judged_by_the_new_one() {
	let configure = json!([{ "sleep": 200 }, options("large")]);
	let script = json!({ "start": [options("small")], "configure": configure, "prompt": echoes() });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client.updates_until(|update| return runs_on(update, "small")).await;
	change_model(&mut client, &session, "large").await;

	// The agent has not answered the change yet.
	let updates = turn(&mut client, &session, &[image(PNG, &png(1, 1, 0))]).await;

	assert!(updates.iter().any(|update| return runs_on(update, "large")));
}

#[tokio::test]
async fn a_change_of_the_model_that_the_agent_refuses_leaves_the_images_of_the_model_before() {
	let script = json!({ "start": [options("large")], "configure": [options("large")], "prompt": echoes() });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client.updates_until(|update| return runs_on(update, "large")).await;
	change_model(&mut client, &session, "small").await;
	client.updates_until(|update| return runs_on(update, "large")).await;

	turn(&mut client, &session, &[image(PNG, &png(1, 1, 0))]).await;
}

#[tokio::test]
async fn a_transcript_with_images_stays_short() {
	let (_fixture, mut client, session) = session_on("large").await;
	let mebibyte = image(PNG, &png(1, 1, 1024 * 1024));

	prompt(&mut client, &session, &[mebibyte.clone(), mebibyte])
		.await
		.expect("the host takes the prompt");

	// The agent echoes the prompt, which no agent of Jade does, so only what the host adds counts.
	let updates = client.updates_until(ends_turn).await;
	let live = serde_json::to_string(&prompt_of(&updates)).expect("the message encodes");

	let transcript = snapshot(&mut client, &session).await.transcript;
	let stored = serde_json::to_string(&transcript[0]).expect("the entry encodes");

	assert!(matches!(&transcript[0], TranscriptEntry::Message(message) if message.role == MessageRole::User));
	assert!(live.len() < 1024, "{live}");
	assert!(stored.len() < 1024, "{stored}");
}

#[tokio::test]
async fn an_image_stays_after_a_restart_and_goes_with_its_session() {
	let (mut fixture, mut client, session) = session_on("large").await;
	let sent = image("image/jpeg", &jpeg(40, 30, Some(6)));

	turn(&mut client, &session, std::slice::from_ref(&sent)).await;
	drop(client);
	fixture.restart().await;

	let mut client = fixture.client().await;
	let transcript = snapshot(&mut client, &session).await.transcript;

	let Some(TranscriptEntry::Message(message)) = transcript.first() else {
		panic!("the transcript begins with the prompt: {transcript:?}");
	};

	let shown = only_image(&message.content);
	let read_again = read(&mut client, &session, shown).await.expect("the host has the image");

	assert_eq!((shown.width, shown.height), (30, 40), "a viewer shows the photo upright");
	assert_eq!(json!(read_again.data), sent["data"]);
	assert_eq!(stored_images(&fixture), 1);

	let _: Value = client.call_ok("project/remove", &json!({ "project": "first" })).await;
	let error = read(&mut client, &session, shown).await.expect_err("the session is gone");

	assert_eq!(error.code, error_code::SESSION_NOT_FOUND);
	assert_eq!(stored_images(&fixture), 0);
}

#[tokio::test]
async fn an_image_belongs_to_its_session() {
	let (_fixture, mut client, session) = session_on("large").await;
	let other = client.create("second").await.identifier;

	prompt(&mut client, &session, &[image(PNG, &png(1, 1, 0))])
		.await
		.expect("the host takes the prompt");

	let content = client
		.updates_until(
			|update| return matches!(update, Update::SessionMessage(message) if message.role == MessageRole::User),
		)
		.await;

	let shown = only_image(&prompt_of(&content)).clone();
	let error = read(&mut client, &other, &shown)
		.await
		.expect_err("the other session has no image");

	assert_eq!(error.code, error_code::IMAGE_NOT_FOUND);
	assert_eq!(error.data, Some(json!({ "reason": "imageNotFound", "session": other, "image": shown.image })));
}

#[tokio::test]
async fn a_prompt_during_a_turn_keeps_none_of_its_images() {
	let script = json!({ "start": [options("large")], "prompt": [{ "sleep": 300 }, done("turnEnded")] });
	let fixture = Fixture::new(&script);
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	client.updates_until(|update| return runs_on(update, "large")).await;
	prompt(&mut client, &session, &[text("Start")])
		.await
		.expect("the host takes the prompt");

	let error = prompt(&mut client, &session, &[image(PNG, &png(1, 1, 0))])
		.await
		.expect_err("a turn runs");

	assert_eq!(error.code, error_code::TURN_RUNNING);
	assert_eq!(stored_images(&fixture), 0);
}

#[tokio::test]
async fn a_driver_cannot_add_an_image() {
	let fixture = Fixture::new(&json!({ "prompt": [print(&json!({ "type": "image" }))] }));
	let mut client = fixture.client().await;
	let session = client.create("first").await.identifier;

	prompt(&mut client, &session, &[text("Draw")])
		.await
		.expect("the host takes the prompt");

	let updates = client.updates_until(|update| return error_of(update).is_some()).await;
	let error = updates.last().and_then(error_of).expect("the session shows an error");

	assert!(error.message.contains("which only the host adds"), "{}", error.message);
}
