//! The run that lists the models and the permission modes of Claude Code before
//! any session exists (T-0078, T-0152), with the effort and the mode that a
//! session gets when the person picks none (T-0088). Claude Code answers `get_settings` and then
//! `initialize`, in the order of the requests, and ends at the end of its
//! input.

use crate::configuration::applied_effort;
use crate::configuration::permission_modes;
use crate::configuration::read_models;
use crate::configuration::read_permission_mode;
use crate::frame::Frame;
use crate::request;
use jade_protocol::AgentOffer;
use serde_json::Value;

/// The arguments that make Claude Code read and write stream-json and keep no
/// file of the session.
const ARGUMENTS: [&str; 7] = [
	"--print",
	"--input-format",
	"stream-json",
	"--output-format",
	"stream-json",
	"--verbose",
	"--no-session-persistence",
];

/// The identifier of the `get_settings` request of a listing.
const SETTINGS_REQUEST: &str = "jade-settings";

/// The identifier of the `initialize` request of a listing.
const MODELS_REQUEST: &str = "jade-1";

/// What starts a listing: the arguments of `claude`, and the frames that the
/// host writes to it, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
	pub arguments: Vec<String>,
	pub input: Vec<Value>,
}

/// The listing of the models. It asks for the settings first, so that the
/// effort that applies is known when the models come.
pub fn listing() -> Listing {
	let arguments = ARGUMENTS.iter().map(|argument| return (*argument).to_owned()).collect();
	let input = vec![request::get_settings(SETTINGS_REQUEST), request::initialize(MODELS_REQUEST)];

	return Listing { arguments, input };
}

/// What a listing has read so far.
#[derive(Debug, Default)]
pub struct Reading {
	/// The effort that applies when the person picks none, from the answer to
	/// `get_settings`. The rest of that answer holds the person's variables
	/// and tokens, and the reading keeps none of it.
	default_effort: Option<String>,
}

impl Reading {
	/// Reads a line of the listing. Returns the offer once the line is Claude
	/// Code's answer to `initialize`: the models, each with the effort that
	/// applies when it offers that effort, and the permission modes, with the
	/// one that Claude Code started in as the default. Any other line, and an
	/// answer that failed, give nothing.
	pub fn read(&mut self, line: &str) -> Option<AgentOffer> {
		let Some(Frame::ControlResponse(frame)) = Frame::parse(line) else {
			return None;
		};

		let answer = frame.response;

		if answer.subtype != "success" {
			return None;
		}

		if answer.request_id == SETTINGS_REQUEST {
			self.default_effort = applied_effort(&answer.response);

			return None;
		}

		if answer.request_id != MODELS_REQUEST {
			return None;
		}

		let default_effort = self.default_effort.as_deref();

		let default_mode = read_permission_mode(&answer.response);

		return Some(AgentOffer {
			models: read_models(&answer.response)
				.iter()
				.map(|model| return model.describe(default_effort))
				.collect(),
			modes: permission_modes(default_mode.as_deref()),
			default_mode,
		});
	}
}
