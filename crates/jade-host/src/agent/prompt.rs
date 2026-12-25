//! What the host checks of a prompt before anything of it reaches the
//! transcript or the agent (T-0022).

use super::identifier::random_identifier;
use crate::session_store::StoredImage;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use exif::In;
use exif::Tag;
use imagesize::ImageType;
use jade_protocol::ContentBlock;
use jade_protocol::ImageContent;
use jade_protocol::ImageIdentifier;
use jade_protocol::ImageMediaType;
use jade_protocol::ImageSupport;
use jade_protocol::MAXIMUM_IMAGE_LENGTH;
use jade_protocol::MAXIMUM_PROMPT_LENGTH;
use jade_protocol::MessageSender;
use jade_protocol::PromptContent;
use jade_protocol::PromptImage;
use jade_protocol::SessionPromptError;
use jade_protocol::TextContent;
use jade_protocol::method::reason::ImageInvalid;
use jade_protocol::method::reason::ImageTooLarge;
use jade_protocol::method::reason::ImageTypeNotTaken;
use jade_protocol::method::reason::ImagesNotTaken;
use jade_protocol::method::reason::PromptTooLarge;
use jade_protocol::prompt_length;
use std::io::Cursor;

/// A prompt that the host takes.
pub(super) struct CheckedPrompt {
	/// The blocks as the client sent them, which the driver gets.
	pub blocks: Vec<PromptContent>,

	/// The blocks as the transcript has them, where an image is a reference.
	pub content: Vec<ContentBlock>,

	/// The images that the transcript names.
	pub images: Vec<StoredImage>,

	/// Who wrote the blocks, when no person did (T-0200).
	pub senders: Vec<MessageSender>,
}

impl CheckedPrompt {
	/// Checks `blocks`. `support` gives the images that the session takes, and
	/// is asked only for a prompt that has one.
	///
	/// # Errors
	///
	/// Fails with the first image that the host does not take, and when the
	/// blocks are too long together. The reasons about one image come first,
	/// because the person can do something about that image.
	pub(super) fn check(
		blocks: Vec<PromptContent>,
		support: impl FnOnce() -> Result<ImageSupport, ImagesNotTaken>,
	) -> Result<Self, SessionPromptError> {
		let has_images = blocks.iter().any(|block| return matches!(block, PromptContent::Image(_)));
		let support = has_images
			.then(support)
			.transpose()?
			.unwrap_or(ImageSupport { media_types: Vec::new() });

		let mut content = Vec::with_capacity(blocks.len());
		let mut images = Vec::new();

		for (position, block) in blocks.iter().enumerate() {
			content.push(match block {
				PromptContent::Text(text) => ContentBlock::Text(text.clone()),
				PromptContent::Image(image) => {
					let (block, stored) = check_image(position, image, &support)?;

					images.push(stored);

					ContentBlock::Image(block)
				}
				PromptContent::Unknown(unknown) => ContentBlock::Unknown(unknown.clone()),
			});
		}

		check_length(&blocks)?;

		return Ok(Self { blocks, content, images, senders: Vec::new() });
	}

	/// A prompt with a text that another session wrote.
	///
	/// # Errors
	///
	/// Fails when the text is too long.
	pub(super) fn from_session(text: String, sender: MessageSender) -> Result<Self, PromptTooLarge> {
		let text = TextContent::new(text);
		let blocks = vec![PromptContent::Text(text.clone())];

		check_length(&blocks)?;

		return Ok(Self { blocks, content: vec![ContentBlock::Text(text)], images: Vec::new(), senders: vec![sender] });
	}
}

fn check_length(blocks: &[PromptContent]) -> Result<(), PromptTooLarge> {
	let length = prompt_length(blocks);

	if length > MAXIMUM_PROMPT_LENGTH {
		return Err(PromptTooLarge { length, maximum: MAXIMUM_PROMPT_LENGTH });
	}

	return Ok(());
}

/// How long the prompt of the blocks of a message is, as [`prompt_length`]
/// counts it. The base64 of an image has a length that follows from its bytes,
/// so nothing reads them.
pub(super) fn length_of(content: &[ContentBlock]) -> usize {
	let mut encoded = 0;

	let blocks: Vec<PromptContent> = content
		.iter()
		.filter_map(|block| {
			return match block {
				ContentBlock::Text(text) => Some(PromptContent::Text(text.clone())),
				ContentBlock::Image(image) => {
					encoded += base64::encoded_len(image.length, true).unwrap_or(usize::MAX);

					Some(PromptContent::Image(PromptImage {
						media_type: image.media_type.clone(),
						data: String::new(),
					}))
				}
				ContentBlock::Unknown(unknown) => Some(PromptContent::Unknown(unknown.clone())),
				ContentBlock::Thinking(_) => None,
			};
		})
		.collect();

	return prompt_length(&blocks).saturating_add(encoded);
}

/// Checks the image at `position`, and gives it an identifier.
fn check_image(
	position: usize,
	image: &PromptImage,
	support: &ImageSupport,
) -> Result<(ImageContent, StoredImage), SessionPromptError> {
	let media_type = image.media_type.clone();

	if !support.media_types.contains(&media_type) {
		return Err(ImageTypeNotTaken { position, media_type, media_types: support.media_types.clone() }.into());
	}

	let invalid = || return ImageInvalid { position, media_type: media_type.clone() };
	let bytes = BASE64_STANDARD.decode(&image.data).map_err(|_| return invalid())?;

	if bytes.len() > MAXIMUM_IMAGE_LENGTH {
		return Err(ImageTooLarge { position, length: bytes.len(), maximum: MAXIMUM_IMAGE_LENGTH }.into());
	}

	let header = Header::read(&bytes)
		.filter(|header| return header.media_type == media_type)
		.ok_or_else(invalid)?;

	let identifier = ImageIdentifier::new(random_identifier());

	let content = ImageContent {
		image: identifier.clone(),
		media_type: media_type.clone(),
		length: bytes.len(),
		width: header.width,
		height: header.height,
	};

	return Ok((content, StoredImage { identifier, media_type, bytes }));
}

/// What the beginning of an image says about it. The pixels are not decoded.
struct Header {
	media_type: ImageMediaType,
	width: u32,
	height: u32,
}

impl Header {
	/// Nothing for bytes that are no image of a type that the host knows, and for
	/// one without pixels.
	fn read(bytes: &[u8]) -> Option<Self> {
		let media_type = match imagesize::image_type(bytes).ok()? {
			ImageType::Png => ImageMediaType::Png,
			ImageType::Jpeg => ImageMediaType::Jpeg,
			ImageType::Gif => ImageMediaType::Gif,
			ImageType::Webp => ImageMediaType::Webp,
			_ => return None,
		};

		let size = imagesize::blob_size(bytes).ok()?;
		let width = u32::try_from(size.width).ok().filter(|width| return *width > 0)?;
		let height = u32::try_from(size.height).ok().filter(|height| return *height > 0)?;

		if is_on_its_side(bytes) {
			return Some(Self { media_type, width: height, height: width });
		}

		return Some(Self { media_type, width, height });
	}
}

/// Whether the metadata of an image has its viewers turn it by a quarter, as a
/// phone writes for a photo that it took upright.
fn is_on_its_side(bytes: &[u8]) -> bool {
	return exif::Reader::new()
		.read_from_container(&mut Cursor::new(bytes))
		.ok()
		.and_then(|metadata| return metadata.get_field(Tag::Orientation, In::PRIMARY)?.value.get_uint(0))
		.is_some_and(|orientation| return (5..=8).contains(&orientation));
}

#[cfg(test)]
mod tests {
	use super::CheckedPrompt;
	use super::Header;
	use crate::agent::tests::pictures::gif;
	use crate::agent::tests::pictures::jpeg;
	use crate::agent::tests::pictures::png;
	use crate::agent::tests::pictures::webp;
	use base64::Engine;
	use base64::prelude::BASE64_STANDARD;
	use jade_protocol::AgentIdentifier;
	use jade_protocol::ImageMediaType;
	use jade_protocol::ImageSupport;
	use jade_protocol::MAXIMUM_IMAGE_LENGTH;
	use jade_protocol::MAXIMUM_PROMPT_LENGTH;
	use jade_protocol::PromptContent;
	use jade_protocol::PromptImage;
	use jade_protocol::SessionPromptError;
	use jade_protocol::TextContent;
	use jade_protocol::method::reason::ImagesNotTaken;
	use jade_protocol::prompt_length;

	/// Every type that this version of the protocol knows.
	fn everything() -> ImageSupport {
		return ImageSupport {
			media_types: vec![
				ImageMediaType::Png,
				ImageMediaType::Jpeg,
				ImageMediaType::Gif,
				ImageMediaType::Webp,
				ImageMediaType::Unknown("image/bmp".to_owned()),
			],
		};
	}

	fn image(media_type: ImageMediaType, data: impl Into<String>) -> PromptContent {
		return PromptContent::Image(PromptImage { media_type, data: data.into() });
	}

	fn encoded(media_type: ImageMediaType, bytes: &[u8]) -> PromptContent {
		return image(media_type, BASE64_STANDARD.encode(bytes));
	}

	fn check(blocks: Vec<PromptContent>) -> Result<CheckedPrompt, SessionPromptError> {
		return CheckedPrompt::check(blocks, || return Ok(everything()));
	}

	#[test]
	fn the_header_gives_the_type_and_the_size() {
		let cases = [
			(png(300, 200, 0), ImageMediaType::Png),
			(jpeg(300, 200, None), ImageMediaType::Jpeg),
			(gif(300, 200), ImageMediaType::Gif),
			(webp(300, 200), ImageMediaType::Webp),
		];

		for (bytes, media_type) in cases {
			let header = Header::read(&bytes).expect("the bytes are an image");

			assert_eq!((header.media_type, header.width, header.height), (media_type, 300, 200));
		}
	}

	#[test]
	fn a_photo_that_lies_on_its_side_has_the_size_that_a_viewer_shows() {
		for (orientation, size) in [(1, (300, 200)), (3, (300, 200)), (6, (200, 300)), (8, (200, 300))] {
			let header = Header::read(&jpeg(300, 200, Some(orientation))).expect("the bytes are an image");

			assert_eq!((header.width, header.height), size, "orientation {orientation}");
		}
	}

	#[test]
	fn bytes_that_are_no_image_of_their_type_are_refused() {
		let cases = [
			("no base64", image(ImageMediaType::Png, "not base64")),
			("no padding", image(ImageMediaType::Png, "iVBORw")),
			("nothing", image(ImageMediaType::Png, "")),
			("another type", encoded(ImageMediaType::Png, &jpeg(1, 1, None))),
			("a cut header", encoded(ImageMediaType::Png, &png(1, 1, 0)[..20])),
			("no pixels", encoded(ImageMediaType::Png, &png(0, 1, 0))),
			("a type that the host does not know", encoded(ImageMediaType::Unknown("image/bmp".to_owned()), b"BM")),
		];

		for (name, block) in cases {
			let error = check(vec![block]).err();

			assert!(matches!(error, Some(SessionPromptError::ImageInvalid(_))), "{name}: {error:?}");
		}
	}

	#[test]
	fn the_largest_image_is_taken_and_a_larger_one_is_not() {
		let header = png(1, 1, 0).len();
		let largest = encoded(ImageMediaType::Png, &png(1, 1, MAXIMUM_IMAGE_LENGTH - header));
		let larger = encoded(ImageMediaType::Png, &png(1, 1, MAXIMUM_IMAGE_LENGTH - header + 1));

		assert!(check(vec![largest]).is_ok());
		assert!(matches!(check(vec![larger]).err(), Some(SessionPromptError::ImageTooLarge(_))));
	}

	#[test]
	fn the_longest_prompt_is_taken_and_a_longer_one_is_not() {
		let around = prompt_length(&[PromptContent::Text(TextContent::new(""))]);
		let text = |length: usize| return vec![PromptContent::Text(TextContent::new("a".repeat(length)))];

		assert!(check(text(MAXIMUM_PROMPT_LENGTH - around)).is_ok());
		assert!(matches!(
			check(text(MAXIMUM_PROMPT_LENGTH - around + 1)).err(),
			Some(SessionPromptError::PromptTooLarge(_))
		));
	}

	#[test]
	fn a_prompt_without_images_needs_no_model_that_takes_them() {
		let not_taken = || return Err(ImagesNotTaken { agent: AgentIdentifier::new("agent"), model: None });

		let text = CheckedPrompt::check(vec![PromptContent::Text(TextContent::new("Hi"))], not_taken);
		let image = CheckedPrompt::check(vec![image(ImageMediaType::Png, "not base64")], not_taken);

		assert!(text.is_ok());
		assert!(matches!(image.err(), Some(SessionPromptError::ImagesNotTaken(_))));
	}
}
