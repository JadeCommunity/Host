use crate::Capabilities;
use crate::Frame;
use crate::FrameError;
use crate::HEADER_LENGTH;
use crate::MAXIMUM_PAYLOAD_LENGTH;
use crate::Message;
use crate::ProtocolVersion;
use crate::Request;
use crate::RequestIdentifier;
use crate::Response;
use crate::ResponsePayload;
use crate::VersionRange;
use crate::error_code;
use crate::read_frame;
use crate::write_frame;
use serde_json::Value;
use serde_json::json;
use std::error::Error;
use tokio::io::AsyncWriteExt;

type TestResult = Result<(), Box<dyn Error>>;

const fn range(minimum: u32, maximum: u32) -> VersionRange {
	return VersionRange { minimum: ProtocolVersion(minimum), maximum: ProtocolVersion(maximum) };
}

fn raw_frame(length: usize, kind: u8, payload: &[u8]) -> Vec<u8> {
	let mut bytes = Vec::with_capacity(HEADER_LENGTH + payload.len());
	bytes.extend_from_slice(&u32::try_from(length).unwrap_or(u32::MAX).to_be_bytes());
	bytes.push(kind);
	bytes.extend_from_slice(payload);

	return bytes;
}

#[tokio::test]
async fn text_and_binary_frames_round_trip() -> TestResult {
	let (mut writer, mut reader) = tokio::io::duplex(1024);

	write_frame(&mut writer, &Frame::Text("hello".to_owned())).await?;
	write_frame(&mut writer, &Frame::Binary(vec![0, 1, 2])).await?;

	assert_eq!(read_frame(&mut reader).await?, Some(Frame::Text("hello".to_owned())));
	assert_eq!(read_frame(&mut reader).await?, Some(Frame::Binary(vec![0, 1, 2])));

	return Ok(());
}

#[tokio::test]
async fn a_frame_has_a_length_and_a_kind_in_front_of_the_payload() -> TestResult {
	let mut bytes = Vec::new();

	write_frame(&mut bytes, &Frame::Binary(vec![9, 8])).await?;

	assert_eq!(bytes, [0, 0, 0, 2, 1, 9, 8]);

	return Ok(());
}

#[tokio::test]
async fn reading_at_the_end_of_the_stream_gives_nothing() -> TestResult {
	let mut reader: &[u8] = &[];

	assert_eq!(read_frame(&mut reader).await?, None);

	return Ok(());
}

#[tokio::test]
async fn a_stream_that_ends_inside_a_frame_is_an_error() {
	let mut reader: &[u8] = &[0, 0, 0, 5, 0, b'a'];

	let error = read_frame(&mut reader).await.expect_err("the frame is cut short");

	assert!(matches!(error, FrameError::Io(_)));
	assert!(!error.is_recoverable());
}

/// The text of a frame that is one byte too long and begins with `beginning`.
fn too_long(beginning: &str) -> String {
	return format!("{beginning}{}", "a".repeat(MAXIMUM_PAYLOAD_LENGTH + 1 - beginning.len()));
}

#[tokio::test]
async fn a_frame_longer_than_the_maximum_names_its_request_and_leaves_the_stream_at_the_next_frame() -> TestResult {
	let requests = [
		(r#"{"jsonrpc":"2.0","id":7,"method":"run","params":""#, Some(RequestIdentifier::Number(7))),
		(r#"{"params":{"id":1},"id":"seven","method":""#, Some(RequestIdentifier::Text("seven".to_owned()))),
		(r#"{"jsonrpc":"2.0","method":"run","params":""#, None),
		(r#"{"jsonrpc":"2.0","id":""#, None),
		("a", None),
	];

	for (beginning, identifier) in requests {
		let text = too_long(beginning);
		let mut bytes = raw_frame(text.len(), 0, text.as_bytes());
		bytes.extend(raw_frame(1, 0, b"c"));
		let mut reader = bytes.as_slice();

		let error = read_frame(&mut reader).await.expect_err("the frame is too long");

		assert!(error.is_recoverable());
		assert!(
			matches!(&error, FrameError::TooLong { length, request, .. } if *length == text.len() && *request == identifier),
			"{beginning}: {error:?}"
		);

		assert_eq!(read_frame(&mut reader).await?, Some(Frame::Text("c".to_owned())));
	}

	return Ok(());
}

#[tokio::test]
async fn a_stream_that_ends_inside_a_frame_that_is_too_long_is_an_error() {
	for payload in [&[][..], &[b'a'; 5000]] {
		let bytes = raw_frame(MAXIMUM_PAYLOAD_LENGTH + 1, 0, payload);
		let mut reader = bytes.as_slice();

		let error = read_frame(&mut reader).await.expect_err("the frame is cut short");

		assert!(matches!(error, FrameError::Io(_)));
		assert!(!error.is_recoverable());
	}
}

#[test]
fn only_a_frame_longer_than_the_maximum_has_an_excessive_length() {
	let length = MAXIMUM_PAYLOAD_LENGTH + 1;

	assert_eq!(Frame::Binary(vec![0; MAXIMUM_PAYLOAD_LENGTH]).excessive_length(), None);
	assert_eq!(Frame::Binary(vec![0; length]).excessive_length(), Some(length));
	assert_eq!(Frame::Text(too_long("")).excessive_length(), Some(length));
	assert_eq!(crate::ErrorObject::message_too_long(length).code, error_code::MESSAGE_TOO_LONG);
}

#[tokio::test]
async fn writing_a_frame_longer_than_the_maximum_fails() {
	let frame = Frame::Binary(vec![0; MAXIMUM_PAYLOAD_LENGTH + 1]);
	let mut bytes = Vec::new();

	let error = write_frame(&mut bytes, &frame).await.expect_err("the frame is too long");

	assert!(matches!(error, FrameError::TooLong { .. }));
	assert_eq!(bytes, Vec::<u8>::new());
}

#[tokio::test]
async fn an_unknown_kind_leaves_the_stream_at_the_next_frame() -> TestResult {
	let mut bytes = raw_frame(2, 7, b"ab");
	bytes.extend(raw_frame(1, 0, b"c"));
	let mut reader = bytes.as_slice();

	let error = read_frame(&mut reader).await.expect_err("the kind is unknown");

	assert!(matches!(error, FrameError::UnknownKind { kind: 7 }));
	assert!(error.is_recoverable());
	assert_eq!(read_frame(&mut reader).await?, Some(Frame::Text("c".to_owned())));

	return Ok(());
}

#[tokio::test]
async fn text_that_is_not_utf8_leaves_the_stream_at_the_next_frame() -> TestResult {
	let mut bytes = raw_frame(1, 0, &[0xff]);
	bytes.extend(raw_frame(1, 1, &[1]));
	let mut reader = bytes.as_slice();

	let error = read_frame(&mut reader).await.expect_err("the text is not UTF-8");

	assert!(matches!(error, FrameError::InvalidText));
	assert!(error.is_recoverable());
	assert_eq!(read_frame(&mut reader).await?, Some(Frame::Binary(vec![1])));

	return Ok(());
}

#[tokio::test]
async fn a_frame_written_in_pieces_is_read_whole() -> TestResult {
	let (mut writer, mut reader) = tokio::io::duplex(1024);
	let bytes = raw_frame(3, 0, b"abc");

	for piece in bytes.chunks(2) {
		writer.write_all(piece).await?;
		writer.flush().await?;
	}

	assert_eq!(read_frame(&mut reader).await?, Some(Frame::Text("abc".to_owned())));

	return Ok(());
}

#[test]
fn the_highest_version_in_both_ranges_is_chosen() {
	assert_eq!(range(1, 3).highest_common(&range(2, 5)), Some(ProtocolVersion(3)));
	assert_eq!(range(1, 3).highest_common(&range(3, 3)), Some(ProtocolVersion(3)));
	assert_eq!(range(2, 4).highest_common(&range(1, 2)), Some(ProtocolVersion(2)));
}

#[test]
fn ranges_that_do_not_overlap_have_no_common_version() {
	assert_eq!(range(1, 2).highest_common(&range(3, 4)), None);
	assert_eq!(range(5, 1).highest_common(&range(1, 5)), None);
}

#[test]
fn capabilities_that_a_side_leaves_out_are_off() -> TestResult {
	let capabilities: Capabilities = serde_json::from_value(json!({}))?;

	assert_eq!(capabilities, Capabilities::default());

	return Ok(());
}

#[test]
fn a_request_with_an_identifier_and_a_key_parses() -> TestResult {
	let text = r#"{"jsonrpc":"2.0","id":4,"method":"run","idempotencyKey":"K","params":{"a":1}}"#;

	let message = Message::parse(text)?;

	let expected = Request::new(RequestIdentifier::Number(4), "run", Some(json!({"a": 1}))).with_idempotency_key("K");
	assert_eq!(message, Message::Request(expected));

	return Ok(());
}

#[test]
fn a_message_without_an_identifier_is_a_notification() -> TestResult {
	let message = Message::parse(r#"{"jsonrpc":"2.0","method":"ping"}"#)?;

	assert!(matches!(message, Message::Notification(notification) if notification.method == "ping"));

	return Ok(());
}

#[test]
fn a_message_with_a_result_is_a_response() -> TestResult {
	let message = Message::parse(r#"{"jsonrpc":"2.0","id":"a","result":null}"#)?;

	let expected = Response::success(RequestIdentifier::Text("a".to_owned()), Value::Null);
	assert_eq!(message, Message::Response(expected));

	return Ok(());
}

#[test]
fn text_that_is_not_json_is_a_parse_error() {
	let error = Message::parse("{").expect_err("not JSON");

	assert_eq!(error.code, error_code::PARSE_ERROR);
}

#[test]
fn json_that_is_not_a_message_is_an_invalid_request() {
	for text in ["[]", "3", r#"{"id":1}"#, r#"{"jsonrpc":"1.0","id":1,"method":"x"}"#, r#"{"jsonrpc":"2.0","id":1}"#] {
		let error = Message::parse(text).expect_err(text);

		assert_eq!(error.code, error_code::INVALID_REQUEST, "{text}");
	}
}

#[test]
fn a_response_without_an_identifier_writes_null() -> TestResult {
	let error = crate::ErrorObject::new(error_code::PARSE_ERROR, "no");

	let value = serde_json::to_value(Response::failure(None, error))?;

	assert_eq!(value, json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "no"}}));

	return Ok(());
}

#[test]
fn a_null_result_stays_a_success() -> TestResult {
	let response = Response::success(RequestIdentifier::Number(1), Value::Null);

	let text = serde_json::to_string(&response)?;

	assert_eq!(text, r#"{"jsonrpc":"2.0","id":1,"result":null}"#);
	assert!(matches!(response.payload, ResponsePayload::Success { .. }));

	return Ok(());
}
