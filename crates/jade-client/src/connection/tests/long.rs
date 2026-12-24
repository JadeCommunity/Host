//! Messages that do not fit in a frame (T-0151): the updates that arrive in
//! parts, and the answers that the host cannot send.

use super::support::Echo;
use super::support::Harness;
use super::support::TestHost;
use super::support::TestResult;
use super::support::barrier;
use super::support::next_update;
use super::support::removed;
use super::support::removed_update;
use super::support::within;
use crate::Client;
use crate::RequestError;
use jade_protocol::MAXIMUM_PAYLOAD_LENGTH;
use jade_protocol::Topic;
use jade_protocol::error_code;
use serde_json::Value;

/// A name that makes an update longer than a frame. A character of it takes
/// two bytes, so that a cut in the middle of one would show, and a quotation
/// mark is longer in JSON.
fn long_name() -> String {
	return "ééééééééééééééé\"".repeat(MAXIMUM_PAYLOAD_LENGTH / 31);
}

#[tokio::test]
async fn connection_takes_an_update_that_does_not_fit_in_a_frame_in_its_order() -> TestResult {
	let harness = Harness::new()?;
	let mut host = TestHost::new(8);
	host.serve(&harness.state_directory)?;

	let long = long_name();
	host.index.publish(removed("before"));
	host.index.publish(removed(&long));
	host.index.publish(removed("after"));

	let proxy = harness.proxy()?;
	let client = Client::start(harness.through_proxy());
	let mut index = client.subscribe_from(Topic::Index, Some(0));

	for (sequence, name) in [(1, "before"), (2, long.as_str()), (3, "after")] {
		let update = next_update(&mut index).await?;

		assert_eq!(update.sequence, sequence);
		assert!(update.payload == removed_update(name), "the update {sequence} arrives as the host sent it");
	}

	assert_eq!(proxy.accepted(), 1, "the connection stays");

	return Ok(());
}

#[tokio::test]
async fn connection_goes_on_when_the_caller_drops_a_subscription_whose_update_arrives_in_parts() -> TestResult {
	let harness = Harness::new()?;
	let mut host = TestHost::new(8);
	host.serve(&harness.state_directory)?;
	host.index.publish(removed(&long_name()));

	let proxy = harness.proxy()?;
	let client = Client::start(harness.through_proxy());

	let index = client.subscribe_from(Topic::Index, Some(0));
	barrier(&client).await?;
	drop(index);

	let mut agents = client.subscribe_from(Topic::Agents, Some(0));
	host.agents.publish(removed("other"));

	assert_eq!(next_update(&mut agents).await?.payload, removed_update("other"));
	assert_eq!(proxy.accepted(), 1, "the connection stays");

	return Ok(());
}

#[tokio::test]
async fn connection_fails_only_the_request_whose_answer_does_not_fit_in_a_frame() -> TestResult {
	let harness = Harness::new()?;
	let mut host = TestHost::new(8);
	host.serve(&harness.state_directory)?;

	let proxy = harness.proxy()?;
	let client = Client::start(harness.through_proxy());

	let error = within(client.request::<super::support::Long>(&Value::Null))
		.await?
		.expect_err("the answer does not fit");

	let RequestError::Host(error) = error else {
		return Err(format!("the host answers with an error of its own: {error}").into());
	};

	assert_eq!(error.code, error_code::MESSAGE_TOO_LONG);
	assert_eq!(within(client.request::<Echo>(&Value::Null)).await??, Value::Null);
	assert_eq!(proxy.accepted(), 1, "the connection stays");

	return Ok(());
}
