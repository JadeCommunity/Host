use serde::Serialize;
use serde::de::DeserializeOwned;
use std::error::Error;
use std::fmt::Debug;

mod agent_tool;
mod changes;
#[cfg(feature = "framing")]
mod framing;
mod image;
mod location;
mod mention;
mod method_error;
mod queue;
mod round_trip;
mod samples;
mod schema;
mod topic;
mod unknown;

type TestResult = Result<(), Box<dyn Error>>;

/// Encodes `value` to JSON, decodes it again, and checks that it is the same
/// value, and that encoding it again gives the same JSON.
fn assert_round_trip<T>(value: &T) -> TestResult
where
	T: Serialize + DeserializeOwned + PartialEq + Debug,
{
	let text = serde_json::to_string(value)?;
	let decoded: T = serde_json::from_str(&text)?;

	assert_eq!(&decoded, value, "{text}");
	assert_eq!(serde_json::to_string(&decoded)?, text);

	return Ok(());
}
