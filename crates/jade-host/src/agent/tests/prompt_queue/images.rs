//! Prompts with images that wait.

use super::support::QueuedSession;
use super::support::script;
use super::support::sent;
use super::support::text;
use super::support::waiting;
use crate::agent::tests::pictures::image;
use crate::agent::tests::pictures::png;
use crate::agent::tests::script::done;
use crate::agent::tests::script::print;
use crate::session_store::DATABASE_FILE_NAME;
use crate::test_support::within;
use jade_protocol::ContentBlock;
use jade_protocol::ImageContent;
use jade_protocol::PromptImage;
use jade_protocol::PromptQueue;
use jade_protocol::QueuePause;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::error_code;
use rusqlite::Connection;
use serde_json::Value;
use serde_json::json;

const PNG: &str = "image/png";

/// Prints the options of the session, on `model`. The model `large` takes PNG,
/// and `small` takes no images.
fn options(model: &str) -> Value {
	return print(&json!({ "type": "options", "model": model, "images": { "mediaTypes": [PNG] } }));
}

/// A session on the model `large` whose turn runs. A change of the model goes to
/// `changed`.
async fn session(changed: &str) -> QueuedSession {
	let mut script = script(&done("turnEnded"));
	script["prompt"] = json!([{ "keep": "kept.jsonl" }, options("large"), print(&json!({ "type": "ask" }))]);
	script["configure"] = json!([options(changed)]);

	let mut queue = QueuedSession::new(&script).await;

	queue.prompt("first").await;
	queue.until_asked().await;

	return queue;
}

/// The blocks `text` and an image with `padding` bytes after its header.
fn with_image(caption: &str, padding: usize) -> Value {
	return json!([{ "type": "text", "text": caption }, image(PNG, &png(3, 2, padding))]);
}

fn image_of(queue: &PromptQueue, position: usize) -> &ImageContent {
	return queue.prompts[position]
		.content
		.iter()
		.find_map(|block| {
			return match block {
				ContentBlock::Image(image) => Some(image),
				_ => None,
			};
		})
		.expect("the prompt has an image");
}

async fn change_model(queue: &mut QueuedSession, model: &str) {
	let change = json!({ "option": "model", "value": { "type": "select", "value": model } });

	queue.call_ok("session/set_config_option", change).await;
	queue
		.until(|update| {
			return matches!(
				update,
				Update::SessionConfigurationOptions(options)
					if jade_protocol::current_model(&options.configuration_options) == Some(model)
			);
		})
		.await;
}

/// The identifiers of the images that the database has.
fn stored_images(queue: &QueuedSession) -> Vec<String> {
	return Connection::open(queue.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
		.expect("the database opens")
		.prepare("SELECT identifier FROM images")
		.expect("the statement is right")
		.query_map([], |row| return row.get(0))
		.expect("the images read")
		.collect::<Result<_, _>>()
		.expect("the images read");
}

#[tokio::test]
async fn an_image_waits_with_its_prompt_and_the_agent_gets_it() {
	let mut queue = session("large").await;
	let blocks = with_image("Look", 1000);

	queue.send(&blocks).await.expect("the prompt waits");

	let snapshot = queue.snapshot().await;
	let shown = image_of(&snapshot.queue, 0).clone();

	let read = queue
		.call("session/read_image", json!({ "image": shown.image }))
		.await
		.expect("the host has the image");

	let read: PromptImage = serde_json::from_value(read).expect("the image decodes");

	assert_eq!((shown.width, shown.height), (3, 2));
	assert_eq!(json!(read.data), blocks[1]["data"]);

	queue.finish().await;
	queue.until_asked().await;

	assert_eq!(queue.read_by_agents()[1]["content"], blocks);
	assert_eq!(stored_images(&queue), [shown.image.to_string()], "the image is in the transcript now");
}

#[tokio::test]
async fn the_updates_of_a_queue_carry_no_bytes_and_only_the_prompt_that_changed() {
	const PADDING: usize = 1024 * 1024;

	let mut queue = session("large").await;
	let first = queue.send(&with_image("A", PADDING)).await.expect("the prompt waits").message;

	queue.send(&with_image("B", PADDING)).await.expect("the prompt waits");
	queue.call_ok("queue/move", json!({ "message": first })).await;
	queue
		.call_ok("queue/edit", json!({ "message": first, "content": text("changed") }))
		.await;

	let snapshot = queue.snapshot().await;
	let updates = queue
		.until(|update| {
			return matches!(update, Update::SessionQueuedPrompt(prompt)
				if prompt.message == first && prompt.content.len() == 1);
		})
		.await;

	for update in &updates {
		let written = serde_json::to_string(update).expect("the update encodes");

		assert!(written.len() < 1024, "{written}");
	}

	let edited = updates
		.last()
		.map(|update| return serde_json::to_string(update).expect("the update encodes"));

	assert!(edited.is_some_and(|edited| return !edited.contains("\"B\"")));
	assert_eq!(queue.queue, snapshot.queue);
}

#[tokio::test]
async fn an_edit_keeps_the_images_that_it_names_and_the_others_go() {
	let mut queue = session("large").await;
	let message = queue
		.send(&json!([image(PNG, &png(1, 1, 0)), { "type": "text", "text": "A" }, image(PNG, &png(2, 2, 0))]))
		.await
		.expect("the prompt waits")
		.message;

	let blocks = queue.snapshot().await.queue.prompts[0].content.clone();
	let kept = [json!({ "type": "text", "text": "Only this one" }), json!(blocks[2])];

	queue
		.call_ok("queue/edit", json!({ "message": message, "content": kept }))
		.await;

	let snapshot = queue.snapshot().await;
	let shown = image_of(&snapshot.queue, 0).clone();

	assert_eq!((snapshot.queue.prompts[0].content.len(), shown.width), (2, 2));
	assert_eq!(stored_images(&queue), [shown.image.to_string()]);

	// The image that went cannot come back.
	let error = queue
		.call("queue/edit", json!({ "message": message, "content": [blocks[0]] }))
		.await
		.expect_err("the prompt no longer has the image");

	assert_eq!(error.code, error_code::IMAGE_NOT_FOUND);

	queue.call_ok("queue/remove", json!({ "message": message })).await;

	assert!(stored_images(&queue).is_empty(), "the images go with their prompt");
}

#[tokio::test]
async fn an_edit_that_makes_a_prompt_too_long_with_its_images_is_refused() {
	let mut queue = session("large").await;
	let message = queue
		.send(&with_image("A", 8 * 1024 * 1024 - 100))
		.await
		.expect("the prompt waits")
		.message;

	let image = json!(queue.snapshot().await.queue.prompts[0].content[1]);
	let long = |length: usize| return json!([{ "type": "text", "text": "a".repeat(length) }, image]);

	queue
		.call_ok("queue/edit", json!({ "message": message, "content": long(1024 * 1024) }))
		.await;

	let error = queue
		.call("queue/edit", json!({ "message": message, "content": long(2 * 1024 * 1024) }))
		.await
		.expect_err("the prompt is too long");

	assert_eq!(error.code, error_code::PROMPT_TOO_LARGE);
	assert_eq!(super::support::text_of(&queue.snapshot().await.queue.prompts[0].content).len(), 1024 * 1024);
}

#[tokio::test]
async fn a_prompt_whose_images_the_new_model_does_not_take_pauses_the_queue() {
	let mut queue = session("small").await;
	let message = queue.send(&with_image("Look", 0)).await.expect("the prompt waits").message;

	change_model(&mut queue, "small").await;

	let error = queue
		.call("queue/send_now", json!({ "message": message }))
		.await
		.expect_err("the model takes no images");

	assert_eq!(error.code, error_code::IMAGES_NOT_TAKEN);
	assert_eq!(queue.snapshot().await.turn.state, TurnState::WaitingForAnswer, "the turn goes on");

	queue.finish().await;
	queue.until_rest().await;

	assert_eq!(waiting(&queue.queue), ["Look"]);
	assert_eq!(queue.queue.paused, Some(QueuePause::ImagesNotTaken));

	let error = queue
		.call("queue/continue", json!({}))
		.await
		.expect_err("the model takes no images");

	assert_eq!(error.code, error_code::IMAGES_NOT_TAKEN);

	// Without the image, the prompt goes.
	queue
		.call_ok("queue/edit", json!({ "message": message, "content": text("Read") }))
		.await;

	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;

	assert_eq!(queue.prompts_of_agents(), ["first", "Read"]);
	assert_eq!(queue.queue, PromptQueue::default());
}

#[tokio::test]
async fn an_image_waits_over_a_restart_of_the_host() {
	let mut queue = session("large").await;
	let blocks = with_image("Look", 1000);

	queue.send(&blocks).await.expect("the prompt waits");
	within(queue.fixture.restart()).await;
	queue.follow_again().await;
	queue.call_ok("queue/continue", json!({})).await;
	queue.until_asked().await;

	assert_eq!(queue.read_by_agents()[1]["content"], blocks);
}

#[tokio::test]
async fn a_prompt_whose_image_the_database_lost_stays_and_the_session_says_why() {
	let mut queue = session("large").await;

	queue.send(&with_image("Look", 0)).await.expect("the prompt waits");

	Connection::open(queue.fixture.session_folders().with_file_name(DATABASE_FILE_NAME))
		.expect("the database opens")
		.execute("DELETE FROM images", [])
		.expect("the image goes");

	queue.finish().await;
	queue.until_rest().await;

	let snapshot = queue.snapshot().await;
	let error = snapshot.details.error.as_ref().expect("the session shows an error");

	assert_eq!(snapshot.queue.paused, Some(QueuePause::NotReadable));
	assert_eq!((waiting(&snapshot.queue), sent(&snapshot)), (vec!["Look".to_owned()], vec!["first".to_owned()]));
	assert!(error.message.contains("has no image"), "{}", error.message);
}
