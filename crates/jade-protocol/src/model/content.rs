use crate::FileMention;
use crate::ImageContent;
use crate::PromptImage;
use crate::Timestamp;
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

	/// The files that the text of a person names, in its order (T-0168). The text has
	/// them too, so a client and an agent that do not know them lose nothing.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub mentions: Vec<FileMention>,
}

impl TextContent {
	#[must_use]
	pub fn new(text: impl Into<String>) -> Self {
		return Self { text: text.into(), mentions: Vec::new() };
	}
}

/// The reasoning that an agent shows while it works, with the time that it took
/// (T-0181).
///
/// The host keeps the times, so a session that is opened again still has them. A
/// thought that came whole, or from a host of before, has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingContent {
	/// The text of the thought, in Markdown.
	pub text: String,

	/// When the agent started to think. A driver gives it with the first piece
	/// when its agent says so, because a provider can hold the text back until
	/// much of the thought is done. The host takes the time of the first piece
	/// otherwise.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub started_at: Option<Timestamp>,

	/// When the last piece of the thought came. While the agent thinks, it grows
	/// with each piece.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended_at: Option<Timestamp>,
}

impl ThinkingContent {
	/// A thought without times.
	#[must_use]
	pub fn new(text: impl Into<String>) -> Self {
		return Self { text: text.into(), started_at: None, ended_at: None };
	}
}

open_union! {
	/// A block of the content of a message or of a tool call.
	#[derive(Eq)]
	pub enum ContentBlock(tag = "type") {
		/// Text that the person or the agent wrote.
		Text(TextContent) = "text",

		/// The reasoning that an agent shows while it works.
		Thinking(ThinkingContent) = "thinking",

		/// An image that the person added to a prompt. Only the host makes one,
		/// because it keeps the bytes.
		Image(ImageContent) = "image",
	}
}

impl ContentBlock {
	/// Adds the block of a [`MessageChunk`](crate::MessageChunk) to the content of
	/// its message, as the chunk says. The host and a client both do it with this.
	pub fn append_to(&self, content: &mut Vec<Self>) {
		match (content.last_mut(), self) {
			(Some(Self::Text(last)), Self::Text(piece)) => last.text.push_str(&piece.text),
			(Some(Self::Thinking(last)), Self::Thinking(piece)) => {
				last.text.push_str(&piece.text);
				last.ended_at = piece.ended_at.or(last.ended_at);
			}
			_ => content.push(self.clone()),
		}
	}
}

open_union! {
	/// A block of the content of a prompt.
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
