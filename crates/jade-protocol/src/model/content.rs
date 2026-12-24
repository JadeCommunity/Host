use crate::ImageContent;
use crate::PromptImage;
use crate::open::open_union;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::io;

/// The most bytes that the JSON of a prompt takes, as [`prompt_length`] counts
/// them (T-0022).
///
/// It leaves room in a frame for the rest of the request. What sets it is the
/// memory of a plugin, whose driver holds several copies of a prompt while it
/// translates it (`plugin/limits.rs` of `jade-host`).
pub const MAXIMUM_PROMPT_LENGTH: usize = 12 * 1024 * 1024;

/// A piece of text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextContent {
	/// The text, in Markdown when it comes from an agent.
	pub text: String,
}

impl TextContent {
	#[must_use]
	pub fn new(text: impl Into<String>) -> Self {
		return Self { text: text.into() };
	}
}

open_union! {
	/// A block of the content of a message or of a tool call.
	#[derive(Eq)]
	pub enum ContentBlock(tag = "type") {
		/// Text that the person or the agent wrote.
		Text(TextContent) = "text",

		/// The reasoning that an agent shows while it works.
		Thinking(TextContent) = "thinking",

		/// An image that the person added to a prompt. Only the host makes one,
		/// because it keeps the bytes.
		Image(ImageContent) = "image",
	}
}

open_union! {
	/// A block of the content of a prompt. File mentions come later as a new
	/// variant (T-0168).
	#[derive(Eq)]
	pub enum PromptContent(tag = "type") {
		/// Text that the person wrote.
		Text(TextContent) = "text",

		/// An image, when the model of the session takes it.
		Image(PromptImage) = "image",
	}
}

/// How many bytes the JSON of `prompt` takes, which [`MAXIMUM_PROMPT_LENGTH`]
/// limits. A client asks it before it sends a prompt with images.
#[must_use]
pub fn prompt_length(prompt: &[PromptContent]) -> usize {
	let mut length = Length(0);

	// The blocks of a prompt hold strings and objects with string keys, which serde_json always encodes, and the
	// writer never fails.
	serde_json::to_writer(&mut length, prompt).unwrap_or_default();

	return length.0;
}

/// Counts what is written to it.
struct Length(usize);

impl io::Write for Length {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		self.0 += bytes.len();

		return Ok(bytes.len());
	}

	fn flush(&mut self) -> io::Result<()> {
		return Ok(());
	}
}
