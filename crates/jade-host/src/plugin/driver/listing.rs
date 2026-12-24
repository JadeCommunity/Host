use super::start::decode_environment;
use crate::plugin::CallError;
use crate::plugin::bindings::exports::jade::host::driver;
use jade_protocol::AgentOffer;
use std::collections::BTreeMap;

/// What the driver returns to list what an agent offers (`driver.listing`
/// in `wit/host.wit`), after the host checked it: what starts the agent for
/// one short run, and what the host writes to it (T-0078).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelListing {
	/// The arguments of the run, which take the place of those of a session.
	pub arguments: Vec<String>,

	/// The variables of the run, which take the place of those of a session.
	pub environment: BTreeMap<String, String>,

	/// What the host writes to the agent's standard input when it starts.
	pub input: Vec<u8>,
}

/// What a driver wants after a line of a listing (`driver.listing-answer` in
/// `wit/host.wit`), after the host checked it (T-0177).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingAnswer {
	/// Write the bytes to the agent, so that it says more.
	Write(Vec<u8>),

	/// What the agent offers, which ends the listing.
	Offer(AgentOffer),
}

impl ListingAnswer {
	/// Checks what the plugin `plugin` returned.
	pub(in crate::plugin) fn decode(answer: driver::ListingAnswer, plugin: &str) -> Result<Self, CallError> {
		return match answer {
			driver::ListingAnswer::Write(bytes) => Ok(Self::Write(bytes)),
			driver::ListingAnswer::Offer(json) => decode_offer(&json, plugin).map(Self::Offer),
		};
	}
}

impl ModelListing {
	/// Checks what the plugin `plugin` returned.
	pub(in crate::plugin) fn decode(listing: driver::Listing, plugin: &str) -> Result<Self, CallError> {
		let environment = decode_environment(listing.environment, plugin)?;

		return Ok(Self { arguments: listing.arguments, environment, input: listing.input });
	}
}

/// Reads what an agent offers, which the plugin `plugin` found in a line of a
/// listing, as the JSON of `AgentOffer`.
fn decode_offer(json: &str, plugin: &str) -> Result<AgentOffer, CallError> {
	return serde_json::from_str(json).map_err(|error| {
		return CallError::InvalidOffer {
			plugin: plugin.to_owned(),
			reason: format!("the offer does not decode: {error}"),
		};
	});
}
