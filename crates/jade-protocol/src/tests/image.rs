//! Which images a session takes, and how long a prompt is.

use super::TestResult;
use crate::AgentModel;
use crate::ConfigurationOption;
use crate::ConfigurationOptionCategory;
use crate::ConfigurationOptionChoice;
use crate::ConfigurationOptionControl;
use crate::ConfigurationOptionIdentifier;
use crate::ImageMediaType;
use crate::ImageSupport;
use crate::MAXIMUM_IMAGE_LENGTH;
use crate::MAXIMUM_PAYLOAD_LENGTH;
use crate::MAXIMUM_PROMPT_LENGTH;
use crate::PromptContent;
use crate::PromptImage;
use crate::Request;
use crate::RequestIdentifier;
use crate::SelectControl;
use crate::SessionIdentifier;
use crate::SessionPromptParameters;
use crate::TextContent;
use crate::current_model;
use crate::images_taken;
use crate::prompt_length;

fn support(media_type: ImageMediaType) -> ImageSupport {
	return ImageSupport { media_types: vec![media_type] };
}

fn option(category: ConfigurationOptionCategory, choices: &[(&str, Option<ImageSupport>)]) -> ConfigurationOption {
	return ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new(category.as_str()),
		name: category.to_string(),
		description: None,
		category,
		control: ConfigurationOptionControl::Select(SelectControl {
			current_value: choices[0].0.to_owned(),
			choices: choices
				.iter()
				.map(|(value, images)| {
					return ConfigurationOptionChoice {
						value: (*value).to_owned(),
						name: (*value).to_owned(),
						description: None,
						unrestricted: false,
						images: images.clone(),
					};
				})
				.collect(),
		}),
	};
}

fn model(value: &str, images: Option<ImageSupport>) -> AgentModel {
	return AgentModel {
		value: value.to_owned(),
		name: value.to_owned(),
		description: None,
		efforts: Vec::new(),
		default_effort: None,
		images,
	};
}

/// An image whose data has `length` characters of base64.
fn image(length: usize) -> PromptContent {
	return PromptContent::Image(PromptImage { media_type: ImageMediaType::Jpeg, data: "A".repeat(length) });
}

#[test]
fn the_current_model_is_the_value_of_the_option_of_that_category() {
	let options = [
		option(ConfigurationOptionCategory::Mode, &[("plan", None)]),
		option(ConfigurationOptionCategory::Model, &[("small", None), ("large", None)]),
	];

	assert_eq!(current_model(&options), Some("small"));
	assert_eq!(current_model(&options[..1]), None);
}

#[test]
fn the_options_of_a_session_say_which_images_its_model_takes() {
	let options =
		[option(ConfigurationOptionCategory::Model, &[("small", None), ("large", Some(support(ImageMediaType::Png)))])];

	assert_eq!(images_taken("large", &options, &[]), Some(&support(ImageMediaType::Png)));
	assert_eq!(images_taken("small", &options, &[]), None);
	assert_eq!(images_taken("huge", &options, &[]), None);
}

#[test]
fn the_list_of_agents_says_it_for_options_that_say_nothing() {
	let models = [model("small", None), model("large", Some(support(ImageMediaType::Gif)))];
	let silent = [option(ConfigurationOptionCategory::Model, &[("large", None)])];
	let own = [option(ConfigurationOptionCategory::Model, &[("large", Some(support(ImageMediaType::Png)))])];

	assert_eq!(images_taken("large", &[], &models), Some(&support(ImageMediaType::Gif)));
	assert_eq!(images_taken("large", &silent, &models), Some(&support(ImageMediaType::Gif)));
	assert_eq!(images_taken("large", &own, &models), Some(&support(ImageMediaType::Png)));
	assert_eq!(images_taken("small", &silent, &models), None);
}

#[test]
fn a_choice_of_another_option_says_nothing_about_images() {
	let mode = [option(ConfigurationOptionCategory::Mode, &[("large", Some(support(ImageMediaType::Png)))])];

	assert_eq!(images_taken("large", &mode, &[]), None);
}

#[test]
fn the_length_of_a_prompt_is_that_of_its_json() -> TestResult {
	let prompt = [PromptContent::Text(TextContent::new("\"é\"\n😀")), image(400)];

	assert_eq!(prompt_length(&prompt), serde_json::to_string(&prompt)?.len());
	assert_eq!(prompt_length(&[]), 2);

	return Ok(());
}

/// The largest image needs a text beside it now and then, and the largest
/// prompt needs the rest of its request.
#[test]
fn the_limits_fit_in_each_other_and_in_a_frame() -> TestResult {
	let largest_image = image(MAXIMUM_IMAGE_LENGTH.div_ceil(3) * 4);
	let text = PromptContent::Text(TextContent::new("a".repeat(1024 * 1024)));

	assert!(prompt_length(&[text, largest_image]) <= MAXIMUM_PROMPT_LENGTH);

	let around = prompt_length(&[image(0)]);
	let prompt = vec![image(MAXIMUM_PROMPT_LENGTH - around)];

	assert_eq!(prompt_length(&prompt), MAXIMUM_PROMPT_LENGTH);

	let parameters = SessionPromptParameters { session: SessionIdentifier::new("s".repeat(1024)), prompt };
	let request =
		Request::new(RequestIdentifier::Number(i64::MIN), "session/prompt", Some(serde_json::to_value(parameters)?))
			.with_idempotency_key("k".repeat(1024));

	assert!(serde_json::to_string(&request)?.len() <= MAXIMUM_PAYLOAD_LENGTH);

	return Ok(());
}
