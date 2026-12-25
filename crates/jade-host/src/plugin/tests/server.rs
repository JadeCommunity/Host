use super::support::Plugins;
use super::support::detecting;
use super::support::environment;
use super::support::loaded;
use super::support::runner_component;
use super::support::server_manifest;
use super::support::within;
use crate::plugin::CallError;
use crate::plugin::DriverAction;
use crate::plugin::EmbeddedFile;
use crate::plugin::EmbeddedPlugin;
use crate::plugin::LoadError;
use crate::plugin::PluginHost;
use crate::plugin::PluginLimits;
use crate::plugin::PluginOptions;
use jade_protocol::SessionIdentifier;
use std::time::Duration;
use std::time::Instant;

const PROGRAMS: &str = "interfaces = [\"programs\"]";

/// A driver that counts its lines, and throws at the line `throw`.
const DRIVER: &str = "
	export const agents = { detect: () => ({ signIn: { tag: 'unknown' }, support: { tag: 'supported' } }) };
	let lines = 0;
	export const driver = {
		start: () => ({ arguments: ['--test'], environment: [], actions: [] }),
		onOutput: (session, line) => {
			if (line === 'throw') throw new TypeError('not a line');
			return [{ tag: 'write', val: new TextEncoder().encode(`${session} ${++lines}`) }];
		},
		onCommand: () => [],
		onExit: () => [],
		listModels: () => ({ arguments: [], environment: [], input: new Uint8Array() }),
		onListingOutput: () => undefined,
	};
";

fn limits(call_duration: Duration) -> PluginLimits {
	return PluginLimits { call_duration, ..PluginLimits::default() };
}

/// A host with one plugin, `server`, whose manifest has the keys of `extra`.
fn host(plugins: &Plugins, extra: &str, source: &str) -> PluginHost {
	plugins.add_server("server", &server_manifest("server", extra), source);

	let host = plugins.load_servers(PluginLimits::default());

	assert!(host.failures().is_empty(), "{:?}", host.failures());

	return host;
}

async fn version(host: &PluginHost, agent: &str) -> Result<Option<String>, CallError> {
	return within(loaded(host, "server").detect(agent))
		.await
		.map(|status| return status.version);
}

#[tokio::test]
async fn loop_ends_at_the_limit_while_another_plugin_answers() {
	let plugins = Plugins::new();
	let source =
		detecting("(() => { let calls = 0; return (agent) => { while (agent === 'loop'); return ++calls; }; })()");
	plugins.add_server("server", &server_manifest("server", ""), &source);
	plugins.add_server("other", &server_manifest("other", ""), &source);
	let host = plugins.load_servers(limits(Duration::from_secs(2)));
	let start = Instant::now();

	version(&host, "count").await.expect("the first call");

	// The test runs on one thread, so the other call can only run when the loop gives control back.
	let (looping, (other, answered_after)) = tokio::join!(version(&host, "loop"), async {
		let status = within(loaded(&host, "other").detect("count")).await;

		return (status, start.elapsed());
	});

	let next = version(&host, "count").await.expect("the next call works");
	let plugin = host.plugin("server").expect("the plugin loaded");

	assert!(matches!(looping, Err(CallError::TimeLimit { .. })), "{looping:?}");
	assert_eq!(other.expect("the other plugin answers").version.as_deref(), Some("1"));
	assert!(answered_after < Duration::from_millis(1500), "{answered_after:?}");
	assert_eq!(next.as_deref(), Some("1"), "the state of the instance is gone");
	assert_eq!(plugin.instantiation_count(), 2);
}

#[tokio::test]
async fn call_that_fills_the_memory_fails_and_the_next_one_works() {
	let plugins = Plugins::new();
	let source = detecting(
		"(agent) => { const all = []; while (agent === 'fill') all.push(new Array(100_000).fill(1)); return 'found'; }",
	);

	let host = host(&plugins, "", &source);

	let filled = version(&host, "fill").await;

	assert!(matches!(filled, Err(CallError::MemoryLimit { .. })), "{filled:?}");
	assert_eq!(version(&host, "test").await.expect("the next call works").as_deref(), Some("found"));
}

#[tokio::test]
async fn plugin_that_does_not_declare_the_programs_reaches_none() {
	let plugins = Plugins::new();
	let folder = tempfile::tempdir().expect("a temporary folder");
	let file = folder.path().join("ran");
	let source = detecting(&format!(
		"(agent) => agent === 'find' ? find('sh') : run('sh', ['-c', 'echo > {}'], limits).exitCode",
		file.display()
	));

	let host = host(&plugins, "programs = [\"sh\"]", &source);

	let found = version(&host, "find").await.expect("the call works");
	let error = version(&host, "run").await.expect_err("the plugin gets an error");

	assert_eq!(found.as_deref(), Some("undefined"));
	assert!(
		matches!(&error, CallError::Thrown { message, .. } if message.starts_with("ComponentError: sh: ")),
		"{error}"
	);

	assert!(error.to_string().contains("its manifest does not name"), "{error}");
	assert!(!file.exists(), "the program ran");
}

#[tokio::test]
async fn plugin_that_declares_the_programs_runs_them_in_detection_only() {
	let plugins = Plugins::new();
	let source = format!(
		"{}
		const early = (() => {{ try {{ return run('sh', [], limits); }} catch (error) {{ return error.payload; }} }})();",
		detecting("(agent) => agent === 'early' ? early : run('sh', ['-c', 'printf 1.2.3'], limits).standardOutput")
	);

	let host = host(&plugins, PROGRAMS, &source);

	assert_eq!(version(&host, "test").await.expect("the program runs").as_deref(), Some("1.2.3"));
	assert_eq!(version(&host, "early").await.expect("the call works").as_deref(), Some("not-declared"));
}

#[test]
fn manifest_with_a_server_and_a_component_does_not_load() {
	let plugins = Plugins::new();
	plugins.add_server("server", &server_manifest("server", "component = \"plugin.wasm\""), &detecting("() => 1"));

	let host = plugins.load_servers(PluginLimits::default());
	let failure = host.failures().first().expect("the plugin does not load");

	assert!(host.plugin("server").is_none());
	assert!(failure.to_string().contains("a plugin has a server or a component, never both"), "{failure}");
}

#[test]
fn server_that_cannot_be_read_does_not_load() {
	let plugins = Plugins::new();
	plugins.add("missing", &server_manifest("missing", ""));
	let folder = plugins.add("binary", &server_manifest("binary", ""));
	std::fs::write(folder.join("server.js"), [0xff, 0xfe]).expect("the server");

	let host = plugins.load_servers(PluginLimits::default());

	assert_eq!(host.failures().len(), 2);
	assert!(
		host.failures().iter().all(
			|failure| return matches!(&failure.error, LoadError::ReadServer { path, .. } if path.ends_with("server.js"))
		),
		"{:?}",
		host.failures()
	);
}

#[test]
fn host_without_the_runner_does_not_load_a_server() {
	let plugins = Plugins::new();
	plugins.add_server("server", &server_manifest("server", ""), &detecting("() => 1"));

	let host = plugins.load();

	assert!(matches!(host.failures().first().map(|failure| return &failure.error), Some(LoadError::NoRunner)));
}

#[test]
fn runner_that_does_not_compile_is_named_as_the_reason() {
	let plugins = Plugins::new();
	plugins.add_server("server", &server_manifest("server", ""), &detecting("() => 1"));

	let options = PluginOptions::new(PluginLimits::default(), environment()).with_runner(b"not wasm");
	let host = PluginHost::load_with_defaults(&[], Some(plugins.path()), options).expect("the host loads");

	assert!(matches!(host.failures().first().map(|failure| return &failure.error), Some(LoadError::Runner { .. })));
}

#[tokio::test]
async fn server_of_a_default_plugin_runs_from_memory() {
	let manifest = server_manifest("server", "");
	let source = detecting("() => 'from memory'");
	let files = [EmbeddedFile { path: "server.js", contents: source.as_bytes() }];
	let options = PluginOptions::new(PluginLimits::default(), environment()).with_runner(runner_component());

	let host = PluginHost::load_with_defaults(
		&[EmbeddedPlugin { name: "server", manifest: &manifest, files: &files }],
		None,
		options,
	)
	.expect("the host loads");

	assert_eq!(version(&host, "test").await.expect("an answer").as_deref(), Some("from memory"));
}

#[tokio::test]
async fn plugin_that_throws_keeps_its_instance_and_its_sessions() {
	let plugins = Plugins::new();
	let host = host(&plugins, "exports = [\"driver\"]", DRIVER);
	let plugin = host.plugin("server").expect("the plugin loaded");
	let session = SessionIdentifier::new("one");

	let first = within(plugin.on_output(&session, "line")).await.expect("the call works");
	let error = within(plugin.on_output(&session, "throw"))
		.await
		.expect_err("the plugin throws");

	let second = within(plugin.on_output(&session, "line")).await.expect("the next call works");

	assert_eq!(first, [DriverAction::Write(b"one 1".to_vec())]);
	assert_eq!(second, [DriverAction::Write(b"one 2".to_vec())]);
	assert_eq!(error.to_string(), "TypeError: not a line");
	assert!(
		error
			.stack()
			.is_some_and(|stack| return stack.contains("at onOutput (server.js:7:")),
		"{error:?}"
	);

	assert!(!error.discards_instance());
	assert_eq!(plugin.instantiation_count(), 1);
}

#[tokio::test]
async fn server_with_a_syntax_error_says_where_in_the_error_and_in_the_log() {
	let plugins = Plugins::new();
	let host = host(&plugins, "", "const name = 'pi';\nexport const agents = { detect( };\n");

	let error = version(&host, "test").await.expect_err("the server does not load");

	assert!(matches!(&error, CallError::Load { message, .. } if message.starts_with("SyntaxError: ")), "{error}");
	assert!(error.stack().is_some_and(|stack| return stack.contains("server.js:2:")), "{error:?}");

	let log = plugins.log();

	assert!(
		log.contains("server error: starting an instance failed: its server.js does not load: SyntaxError: "),
		"{log}"
	);

	assert!(log.contains("server.js:2:"), "{log}");
}

#[tokio::test]
async fn server_without_the_driver_its_manifest_declares_does_not_start() {
	let plugins = Plugins::new();
	let host = host(&plugins, "exports = [\"driver\"]", &detecting("() => 1"));

	let error = version(&host, "test").await.expect_err("the driver is missing");

	assert!(error.to_string().contains("server.js must export \"driver\""), "{error}");
}

#[tokio::test]
async fn recursion_without_an_end_is_an_error_of_the_plugin() {
	let plugins = Plugins::new();
	let source = detecting(
		"(agent) => {
			const recurse = (depth) => recurse(depth + 1) + 1;
			if (agent === 'function') return recurse(0);
			if (agent === 'text') return JSON.parse('['.repeat(1_000_000));
			return 'found';
		}",
	);

	let host = host(&plugins, "", &source);

	for agent in ["function", "text"] {
		let error = version(&host, agent).await.expect_err("the stack ends");

		assert_eq!(error.to_string(), "RangeError: Maximum call stack size exceeded");
	}

	assert_eq!(host.plugin("server").map(|plugin| return plugin.instantiation_count()), Some(1));
}

#[tokio::test]
async fn message_of_an_error_is_cut_for_the_session_that_shows_it() {
	let plugins = Plugins::new();
	let host = host(&plugins, "", &detecting("() => { throw new Error('é'.repeat(100_000)); }"));

	let message = version(&host, "test").await.expect_err("the plugin throws").to_string();

	assert!(message.len() < 2100 && message.ends_with("é [...]"), "{} bytes", message.len());
}

#[tokio::test]
async fn log_has_what_the_plugin_logs_and_why_its_calls_fail() {
	let plugins = Plugins::new();
	let source = detecting(
		"(agent) => { console.warn('looking for', agent); if (agent === 'old') throw new RangeError('too old'); return 1; }",
	);

	let host = host(&plugins, "", &source);

	version(&host, "test").await.expect("the call works");
	version(&host, "old").await.expect_err("the plugin throws");

	let log = plugins.log();
	let lines: Vec<&str> = log.lines().collect();

	assert!(lines[0].ends_with("Z server warning: looking for test"), "{log}");
	assert!(lines[1].ends_with("Z server warning: looking for old"), "{log}");
	assert!(lines[2].ends_with("Z server error: agents.detect failed: RangeError: too old"), "{log}");
	assert!(lines[3].starts_with("    at version (server.js:3:"), "{log}");
}

#[tokio::test]
async fn host_answers_while_a_plugin_waits_for_a_timer() {
	let plugins = Plugins::new();
	let source =
		detecting("(agent) => new Promise((resolve) => setTimeout(resolve, agent === 'slow' ? 500 : 0, agent))");
	plugins.add_server("server", &server_manifest("server", ""), &source);
	plugins.add_server("other", &server_manifest("other", ""), &source);
	let host = plugins.load_servers(PluginLimits::default());
	version(&host, "test").await.expect("the first call");
	let start = Instant::now();

	let (slow, answered_after) = tokio::join!(version(&host, "slow"), async {
		within(loaded(&host, "other").detect("fast"))
			.await
			.expect("the other plugin answers");

		return start.elapsed();
	});

	assert_eq!(slow.expect("an answer").as_deref(), Some("slow"));
	assert!(answered_after < Duration::from_millis(450), "{answered_after:?}");
}
