use super::support::Plugins;
use super::support::behavior_manifest;
use super::support::within;
use crate::plugin::CallError;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use std::fs;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

const MEMORY_BYTES: usize = 32 * 1024 * 1024;

fn host(plugins: &Plugins) -> PluginHost {
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));

	return plugins.load_with(PluginLimits { memory_bytes: MEMORY_BYTES, call_duration: Duration::from_millis(300) });
}

#[tokio::test]
async fn call_that_never_returns_stops_at_the_time_limit() {
	let plugins = Plugins::new();
	let host = host(&plugins);
	let start = Instant::now();

	let result = within(host.detect("behavior", "loop")).await;

	assert!(matches!(result, Err(CallError::TimeLimit { .. })), "{result:?}");
	assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn host_answers_other_requests_after_a_call_that_never_returns() {
	let plugins = Plugins::new();
	plugins.add_with_component("other", &behavior_manifest("other", "0.6.0", "\"programs\"", ""));
	let host = host(&plugins);

	within(host.detect("behavior", "loop")).await.expect_err("the call is stopped");

	let same = within(host.detect("behavior", "count"))
		.await
		.expect("the plugin answers again");
	let other = within(host.detect("other", "count")).await.expect("the other plugin answers");

	assert_eq!(same.version.as_deref(), Some("1"));
	assert_eq!(other.version.as_deref(), Some("1"));
}

#[tokio::test]
async fn instance_that_failed_a_call_is_replaced_by_a_new_one() {
	let plugins = Plugins::new();
	let host = host(&plugins);

	within(host.detect("behavior", "count")).await.expect("the first call");
	within(host.detect("behavior", "loop")).await.expect_err("the call is stopped");

	let plugin = host.plugin("behavior").expect("the plugin loaded");

	assert!(!within(plugin.has_instance()).await);

	within(host.detect("behavior", "count"))
		.await
		.expect("the plugin answers again");

	assert_eq!(plugin.instantiation_count(), 2);
}

#[tokio::test]
async fn call_that_allocates_past_the_cap_fails() {
	let plugins = Plugins::new();
	let host = host(&plugins);

	let result = within(host.detect("behavior", "allocate")).await;

	assert!(matches!(result, Err(CallError::MemoryLimit { limit: MEMORY_BYTES })), "{result:?}");
}

#[tokio::test]
async fn host_keeps_running_after_a_call_that_allocates_too_much() {
	let plugins = Plugins::new();
	let host = host(&plugins);

	within(host.detect("behavior", "allocate")).await.expect_err("the call fails");

	let status = within(host.detect("behavior", "count"))
		.await
		.expect("the plugin answers again");

	assert_eq!(status.version.as_deref(), Some("1"));
}

#[tokio::test]
async fn call_within_the_memory_cap_succeeds() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));
	let host =
		plugins.load_with(PluginLimits { memory_bytes: 512 * 1024 * 1024, call_duration: Duration::from_secs(30) });

	let status = within(host.detect("behavior", "allocate")).await.expect("the allocation fits");

	assert_eq!(status.version.as_deref(), Some("268435456"));
}

#[tokio::test]
async fn call_that_sleeps_stops_at_the_limit_and_names_it() {
	let plugins = Plugins::new();
	let host = host(&plugins);
	let start = Instant::now();

	let result = within(host.detect("behavior", "sleep")).await;

	let Err(error @ CallError::TimeLimit { limit }) = result else {
		panic!("{result:?}");
	};

	assert_eq!(limit, Duration::from_millis(300));
	assert!(error.to_string().contains("300ms"), "{error}");
	assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
}

#[tokio::test]
async fn host_answers_while_a_plugin_sleeps() {
	let plugins = Plugins::new();
	plugins.add_with_component("other", &behavior_manifest("other", "0.6.0", "\"programs\"", ""));
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));
	let host = plugins.load_with(PluginLimits { memory_bytes: MEMORY_BYTES, call_duration: Duration::from_secs(3) });
	let start = Instant::now();

	let (sleeping, other) = within(async {
		return tokio::join!(host.detect("behavior", "sleep"), async {
			let status = host.detect("other", "count").await;

			return (status, start.elapsed());
		});
	})
	.await;

	let (status, answered_after) = other;

	assert!(matches!(sleeping, Err(CallError::TimeLimit { .. })), "{sleeping:?}");
	assert_eq!(status.expect("the other plugin answers").version.as_deref(), Some("1"));
	assert!(answered_after < Duration::from_secs(2), "{answered_after:?}");
}

#[tokio::test]
async fn host_answers_while_a_plugin_loops() {
	let plugins = Plugins::new();
	plugins.add_with_component("other", &behavior_manifest("other", "0.6.0", "\"programs\"", ""));
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", ""));
	let host = plugins.load_with(PluginLimits { memory_bytes: MEMORY_BYTES, call_duration: Duration::from_secs(3) });
	let start = Instant::now();

	// The test runs on one thread, so the other call can only run when the loop gives control back.
	let (looping, other) = within(async {
		return tokio::join!(host.detect("behavior", "loop"), async {
			let status = host.detect("other", "count").await;

			return (status, start.elapsed());
		});
	})
	.await;

	let (status, answered_after) = other;

	assert!(matches!(looping, Err(CallError::TimeLimit { .. })), "{looping:?}");
	assert!(status.is_ok(), "{status:?}");
	assert!(answered_after < Duration::from_secs(2), "{answered_after:?}");
}

#[tokio::test]
async fn call_after_a_cancelled_one_runs_on_a_new_instance() {
	let plugins = Plugins::new();
	let host = host(&plugins);
	let plugin = host.plugin("behavior").expect("the plugin loaded");

	within(host.detect("behavior", "sleep"))
		.await
		.expect_err("the call is cancelled");

	assert!(!within(plugin.has_instance()).await);

	within(host.detect("behavior", "count")).await.expect("the next call");

	assert_eq!(plugin.instantiation_count(), 2);
}

#[tokio::test]
async fn state_of_the_instance_is_gone_after_a_cancelled_call() {
	let plugins = Plugins::new();
	let host = host(&plugins);

	let first = within(host.detect("behavior", "count")).await.expect("the first call");
	let second = within(host.detect("behavior", "count")).await.expect("the second call");

	within(host.detect("behavior", "sleep"))
		.await
		.expect_err("the call is cancelled");

	let third = within(host.detect("behavior", "count"))
		.await
		.expect("the call after the cancelled one");

	assert_eq!(
		(first.version.as_deref(), second.version.as_deref(), third.version.as_deref()),
		(Some("1"), Some("2"), Some("1"))
	);
}

#[tokio::test]
async fn program_that_outlives_the_call_is_ended() {
	let plugins = Plugins::new();
	plugins.add_with_component("behavior", &behavior_manifest("behavior", "0.6.0", "\"programs\"", "\"sh\""));
	let host = plugins.load_with(PluginLimits { memory_bytes: MEMORY_BYTES, call_duration: Duration::from_secs(2) });

	let folder = tempfile::tempdir().expect("a temporary folder");
	let identifier_file = folder.path().join("identifier");
	let script = format!("echo $$ > {}; exec sleep 60", identifier_file.display());
	let request = format!("run\nsh\n-c\n{script}");
	let start = Instant::now();

	let result = within(host.detect("behavior", &request)).await;

	assert!(matches!(result, Err(CallError::TimeLimit { .. })), "{result:?}");
	assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());

	let identifier = fs::read_to_string(&identifier_file)
		.expect("the program started")
		.trim()
		.to_owned();

	within(async {
		while is_running(&identifier) {
			tokio::time::sleep(Duration::from_millis(50)).await;
		}
	})
	.await;
}

/// Whether a process with this identifier runs. A process that ended and waits
/// for its parent to collect it does not run.
fn is_running(identifier: &str) -> bool {
	let output = Command::new("ps")
		.args(["-o", "stat=", "-p", identifier])
		.stdin(Stdio::null())
		.output()
		.expect("ps runs");

	let state = String::from_utf8_lossy(&output.stdout);

	return !state.trim().is_empty() && !state.trim().starts_with('Z');
}
