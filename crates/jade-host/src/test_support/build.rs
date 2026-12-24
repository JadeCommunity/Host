use crate::configuration::EnvironmentChanges;
use crate::environment::CaptureOptions;
use crate::environment::HostEnvironment;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;
use std::time::Instant;

/// How long building a test component or program may take.
const BUILD_TIMEOUT: Duration = Duration::from_mins(15);

/// Set by the setup script of nextest (`.config/nextest.toml`) once it built
/// every package of `test-plugins`, so that the process of each test does not
/// run Cargo again.
const PLUGINS_BUILT: &str = "JADE_TEST_PLUGINS_BUILT";

/// How long a test may take before it fails. Tests that wait go through
/// [`within`], so that one that hangs fails instead of stopping the run.
const TEST_LIMIT: Duration = Duration::from_secs(60);

/// Builds the component in `test-plugins/<name>` and returns its path.
///
/// It builds with the same Cargo that runs the tests, for `wasm32-wasip2`, in
/// `target/test-plugins`. The build waits at most [`BUILD_TIMEOUT`].
pub fn build_test_component(name: &str) -> PathBuf {
	let target = build(name, &["--target", "wasm32-wasip2"]);

	return target.join(format!("wasm32-wasip2/debug/jade_test_plugin_{name}.wasm"));
}

/// Builds the program `binary` of the package in `test-plugins/<name>` for the
/// host, and returns its path. It builds as [`build_test_component`] does.
pub fn build_test_program(name: &str, binary: &str) -> PathBuf {
	let target = build(name, &[]);

	return target.join(format!("debug/{binary}"));
}

/// The runner of the plugins in JavaScript, which `host:plugins` built.
pub fn runner_component() -> &'static [u8] {
	static COMPONENT: OnceLock<Vec<u8>> = OnceLock::new();

	return COMPONENT.get_or_init(|| {
		let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/wasm32-wasip2/debug/jade_runner.wasm");

		return fs::read(&path).unwrap_or_else(|error| {
			panic!("{}: {error}. Build it with `devenv tasks run host:plugins`", path.display())
		});
	});
}

/// Builds the package in `test-plugins/<name>` into `target/test-plugins`,
/// and returns that folder.
fn build(name: &str, arguments: &[&str]) -> PathBuf {
	let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
	let target = root.join("target/test-plugins");

	if std::env::var_os(PLUGINS_BUILT).is_some() {
		return target;
	}

	let mut build = Command::new(env!("CARGO"))
		.arg("build")
		.args(arguments)
		.arg("--manifest-path")
		.arg(root.join(format!("test-plugins/{name}/Cargo.toml")))
		.arg("--target-dir")
		.arg(&target)
		.stdin(Stdio::null())
		.spawn()
		.expect("cargo starts");

	let deadline = Instant::now() + BUILD_TIMEOUT;

	let status = loop {
		if let Some(status) = build.try_wait().expect("cargo can be waited for") {
			break status;
		}

		assert!(Instant::now() < deadline, "building test-plugins/{name} took longer than {BUILD_TIMEOUT:?}");
		thread::sleep(Duration::from_millis(100));
	};

	assert!(status.success(), "building test-plugins/{name} failed");

	return target;
}

/// Runs `future` and fails the test when it takes longer than [`TEST_LIMIT`].
pub async fn within<T>(future: impl Future<Output = T>) -> T {
	return tokio::time::timeout(TEST_LIMIT, future)
		.await
		.unwrap_or_else(|_| panic!("the test took longer than {TEST_LIMIT:?}"));
}

/// An environment with the `PATH` of the test process, without running a shell.
pub fn environment() -> HostEnvironment {
	return environment_with_path(std::env::var("PATH").unwrap_or_default());
}

/// An environment whose `PATH` starts with `folder`, followed by the `PATH` of
/// the test process, without running a shell.
pub fn environment_with_folder(folder: &Path) -> HostEnvironment {
	let path = std::env::var("PATH").unwrap_or_default();

	return environment_with_path(format!("{}:{path}", folder.display()));
}

fn environment_with_path(path: String) -> HostEnvironment {
	let service = BTreeMap::from([("PATH".to_owned(), path)]);
	let options = CaptureOptions { shell: Some(PathBuf::from("/nonexistent/shell")), ..CaptureOptions::default() };

	return HostEnvironment::capture_with(&options, &EnvironmentChanges::default(), service);
}
