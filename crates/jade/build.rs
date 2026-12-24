//! Embeds the default plugins into the binary (D-0084), and the runner of the
//! plugins in JavaScript (D-0112).
//!
//! It reads `default-plugins.toml`, and for each plugin the `plugin.toml` in
//! `crates/<package>` and the component that the manifest names. The
//! components, the runner among them, come from `devenv tasks run
//! host:plugins`, which builds them for `wasm32-wasip2`. A build that does not
//! find one stops and says so.

use std::env;
use std::fmt::Display;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use toml::Table;
use toml::Value;

const TARGET: &str = "wasm32-wasip2";

/// The package of the runner.
const RUNNER: &str = "jade-runner";

fn main() -> ExitCode {
	return match generate() {
		Ok(()) => ExitCode::SUCCESS,
		Err(message) => {
			// Nothing more can be done when even this line cannot be written.
			drop(directive(format!("error={message}")));

			return ExitCode::FAILURE;
		}
	};
}

fn generate() -> Result<(), String> {
	let crate_directory = PathBuf::from(variable("CARGO_MANIFEST_DIR")?);
	let output = PathBuf::from(variable("OUT_DIR")?);

	let list_path = crate_directory.join("default-plugins.toml");
	let list = read_table(&list_path)?;

	let packages = list
		.get("plugin")
		.and_then(Value::as_array)
		.ok_or_else(|| return format!("{} has no [[plugin]] entry", list_path.display()))?;

	let mut code = String::from(
		"/// The default plugins, from `default-plugins.toml`. The binary carries each manifest, component and file.\n\
		pub const DEFAULT_PLUGINS: &[EmbeddedPlugin<'static>] = &[\n",
	);

	for entry in packages {
		let package = entry
			.get("package")
			.and_then(Value::as_str)
			.ok_or_else(|| return format!("an entry of {} has no package", list_path.display()))?;

		let others = match entry.get("files") {
			None => Vec::new(),
			Some(files) => files
				.as_array()
				.and_then(|files| return files.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
				.ok_or_else(|| return format!("the files of {package} must be a list of paths"))?,
		};

		let folder = crate_directory.join("..").join(package);
		let manifest_path = folder.join("plugin.toml");
		let manifest = read_table(&manifest_path)?;

		let mut files = Vec::new();

		if let Some(component) = manifest.get("component").and_then(Value::as_str) {
			files.push((component.to_owned(), component_path(&output, package)?));
		}

		for other in others {
			files.push((other.to_owned(), folder.join(other)));
		}

		writeln!(code, "\tEmbeddedPlugin::new({package:?}, include_str!({:?}), &[", path_text(&manifest_path)?)
			.map_err(|error| return error.to_string())?;

		directive(format!("rerun-if-changed={}", manifest_path.display()))?;

		for (name, path) in &files {
			directive(format!("rerun-if-changed={}", path.display()))?;

			if !path.is_file() {
				return Err(missing(&format!("the file {name} of the default plugin {package}"), path));
			}

			writeln!(code, "\t\tEmbeddedFile::new({name:?}, include_bytes!({:?})),", path_text(path)?)
				.map_err(|error| return error.to_string())?;
		}

		code.push_str("\t]),\n");
	}

	code.push_str("];\n\n");

	let runner = component_path(&output, RUNNER)?;

	directive(format!("rerun-if-changed={}", runner.display()))?;

	if !runner.is_file() {
		return Err(missing(&format!("the component of {RUNNER}"), &runner));
	}

	writeln!(
		code,
		"/// The component that runs the plugins in JavaScript.\npub const RUNNER: &[u8] = include_bytes!({:?});",
		path_text(&runner)?
	)
	.map_err(|error| return error.to_string())?;

	directive(format!("rerun-if-changed={}", list_path.display()))?;

	return fs::write(output.join("default_plugins.rs"), code).map_err(|error| return error.to_string());
}

/// Why the build stops without `file`, which should be at `path`.
fn missing(file: &str, path: &Path) -> String {
	return format!(
		"{file} is not at {}. Build the components first with `devenv tasks run host:plugins`",
		path.display()
	);
}

/// Where `host:plugins` leaves the component of `package`: in the target
/// directory of this build, for the same profile, under the WebAssembly target.
///
/// `OUT_DIR` is inside `<target>/[<triple>/]<profile>/build`, below a folder for
/// the crate, so the profile directory is the parent of the nearest `build`
/// ancestor. Looking in both parents of the profile directory covers a build
/// with and without `--target`.
fn component_path(output: &Path, package: &str) -> Result<PathBuf, String> {
	let profile = output
		.ancestors()
		.find(|ancestor| return ancestor.file_name().is_some_and(|name| return name == "build"))
		.and_then(Path::parent)
		.ok_or_else(|| return format!("cannot find the profile directory from {}", output.display()))?;

	let profile_name = profile.file_name().ok_or("the profile directory has no name")?;
	let file_name = format!("{}.wasm", package.replace('-', "_"));

	let candidates: Vec<PathBuf> = profile
		.ancestors()
		.skip(1)
		.take(2)
		.map(|root| return root.join(TARGET).join(profile_name).join(&file_name))
		.collect();

	return candidates
		.iter()
		.find(|path| return path.is_file())
		.or_else(|| return candidates.first())
		.cloned()
		.ok_or_else(|| return format!("cannot find the target directory from {}", output.display()));
}

/// Tells Cargo something, with the instruction format of build scripts.
fn directive(instruction: impl Display) -> Result<(), String> {
	return writeln!(io::stdout().lock(), "cargo::{instruction}").map_err(|error| return error.to_string());
}

fn variable(name: &str) -> Result<String, String> {
	return env::var(name).map_err(|error| return format!("{name}: {error}"));
}

fn read_table(path: &Path) -> Result<Table, String> {
	let text = fs::read_to_string(path).map_err(|error| return format!("cannot read {}: {error}", path.display()))?;

	directive(format!("rerun-if-changed={}", path.display()))?;

	return text
		.parse()
		.map_err(|error| return format!("cannot parse {}: {error}", path.display()));
}

fn path_text(path: &Path) -> Result<String, String> {
	return path
		.to_str()
		.map(str::to_owned)
		.ok_or_else(|| return format!("the path {} is not valid UTF-8", path.display()));
}
