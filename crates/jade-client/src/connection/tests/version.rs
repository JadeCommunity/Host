use super::support::Echo;
use super::support::Harness;
use super::support::TestHost;
use super::support::TestResult;
use super::support::wait_for_state;
use super::support::within;
use crate::Client;
use crate::ConnectionState;
use crate::RequestError;
use crate::SubscriptionError;
use jade_protocol::NoCommonVersion;
use jade_protocol::ProtocolVersion;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::Topic;
use jade_protocol::VersionRange;
use serde_json::json;
use std::time::Duration;
use tokio::time::sleep;

#[tokio::test]
async fn connection_reports_both_ranges_and_stops_when_no_version_is_common() -> TestResult {
	let harness = Harness::new()?;
	let mut host = TestHost::new(1024);
	host.serve(&harness.state_directory)?;

	let proxy = harness.proxy()?;

	let newer = VersionRange { minimum: ProtocolVersion(3), maximum: ProtocolVersion(4) };
	let mut configuration = harness.through_proxy();
	configuration.versions = newer;

	let client = Client::start(configuration);

	// Both were made before the client knew that the host is out of range.
	let mut early = client.subscribe(Topic::Index);
	let request = tokio::spawn({
		let client = client.clone();

		async move { client.request::<Echo>(&json!({})).await }
	});

	let state =
		wait_for_state(&client, |state| return matches!(state, ConnectionState::VersionNotSupported(_))).await?;

	let ranges = NoCommonVersion { client: newer, host: SUPPORTED_VERSIONS };
	assert_eq!(state, ConnectionState::VersionNotSupported(ranges));

	// It stops trying: the backoff would have allowed many more attempts.
	sleep(Duration::from_millis(300)).await;

	assert_eq!(proxy.accepted(), 1);
	assert_eq!(client.state(), state);

	let outcome = within(request).await??;
	assert!(matches!(outcome, Err(RequestError::VersionNotSupported(error)) if error == ranges));

	let error = within(early.next()).await?.expect_err("the subscription ended");
	assert_eq!(error, SubscriptionError::VersionNotSupported(ranges));

	// Later calls get the same answer at once.
	let outcome = within(client.request::<Echo>(&json!({}))).await?;
	assert!(matches!(outcome, Err(RequestError::VersionNotSupported(error)) if error == ranges));

	let mut late = client.subscribe(Topic::Agents);
	let error = within(late.next()).await?.expect_err("the subscription ended");
	assert_eq!(error, SubscriptionError::VersionNotSupported(ranges));

	assert_eq!(proxy.accepted(), 1);

	return Ok(());
}
