use crate::AgentModel;
use crate::ConfigurationOption;
use crate::ConfigurationOptionCategory;
use crate::ConfigurationOptionControl;
use crate::ImageIdentifier;
use crate::open::open_enum;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The most bytes of one image in a prompt, before base64 makes them a third
/// longer (T-0022).
///
/// An image of this length fits in a prompt together with 1 MiB of text (see
/// [`MAXIMUM_PROMPT_LENGTH`](crate::MAXIMUM_PROMPT_LENGTH)).
pub const MAXIMUM_IMAGE_LENGTH: usize = 8 * 1024 * 1024;

open_enum! {
	/// The format of an image, as its media type. The host checks the bytes of an
	/// image against it, so it takes only the ones that it knows.
	pub enum ImageMediaType {
		/// A PNG.
		Png = "image/png",

		/// A JPEG.
		Jpeg = "image/jpeg",

		/// A GIF.
		Gif = "image/gif",

		/// A WebP.
		Webp = "image/webp",
	}
}

/// The images that a model takes in a prompt, as the plugin of its agent says
/// (D-0080, T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageSupport {
	/// The media types that the model takes.
	pub media_types: Vec<ImageMediaType>,
}

/// An image that the person adds to a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromptImage {
	pub media_type: ImageMediaType,

	/// The bytes of the image, in base64 with padding (RFC 4648, section 4).
	pub data: String,
}

/// An image of a message. Its bytes stay on the host, and `session/read_image`
/// gives them, so that a transcript with images stays short (T-0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageContent {
	/// What names the image in `session/read_image`. Its bytes never change.
	pub image: ImageIdentifier,

	pub media_type: ImageMediaType,

	/// How many bytes the image has.
	pub length: usize,

	/// The width in pixels, as a viewer shows the image: a photo that says it is
	/// turned has its sides swapped already.
	pub width: u32,

	/// The height in pixels, as a viewer shows the image.
	pub height: u32,
}

/// The model that a session runs on: the current value of the option of
/// category `model`. Nothing while the agent has given no such option.
#[must_use]
pub fn current_model(options: &[ConfigurationOption]) -> Option<&str> {
	return options.iter().find_map(|option| {
		return match &option.control {
			ConfigurationOptionControl::Select(control) if option.category == ConfigurationOptionCategory::Model => {
				Some(control.current_value.as_str())
			}
			_ => None,
		};
	});
}

/// The images that a prompt can carry on `model`. The host refuses by the same
/// rule, so a client that asks this knows it before the person sends.
///
/// `options` are the configuration options of the session, and `models` the
/// models of its agent in the list of agents. The options win, because a
/// project can have models that the list does not. A session without an agent
/// since the host learned about images has options that say nothing, and then
/// the list does. For a new session there are only the models of the list.
#[must_use]
pub fn images_taken<'a>(
	model: &str,
	options: &'a [ConfigurationOption],
	models: &'a [AgentModel],
) -> Option<&'a ImageSupport> {
	let in_options = options
		.iter()
		.filter(|option| return option.category == ConfigurationOptionCategory::Model)
		.find_map(|option| {
			return match &option.control {
				ConfigurationOptionControl::Select(control) => {
					control.choices.iter().find(|choice| return choice.value == model)
				}
				_ => None,
			};
		})
		.and_then(|choice| return choice.images.as_ref());

	return in_options.or_else(|| {
		return models
			.iter()
			.find(|offered| return offered.value == model)
			.and_then(|offered| return offered.images.as_ref());
	});
}
