//! Embeds the default plugins into the binary (D-0084), and the runner of the
//! plugins in JavaScript (D-0112).
//!
//! `default-plugins.toml` pins the release of Plugins that they come from. This
//! script gets the archive of each one with `jade-default-plugins`, which
//! downloads it once into the target directory and checks its hash, and embeds
//! its files. With `JADE_PLUGIN_ARCHIVES`, it takes the archives of that folder
//! as they are, for work on the plugins and on the host at once.
//!
//! The runner is a component that `devenv tasks run host:runner` builds for
//! `wasm32-wasip2`. A build that does not find it stops and says so.

use jade_default_plugins::Archives;
use jade_default_plugins::Release;
use jade_default_plugins::unpack;
use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fmt::Display;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;

const TARGET: &str = "wasm32-wasip2";

/// The variable with the folder of the archives to embed in place of those of the release.
const LOCAL_ARCHIVES: &str = "JADE_PLUGIN_ARCHIVES";

/// The manifest of a plugin, in its archive.
const MANIFEST: &str = "plugin.toml";

fn main() -> ExitCode {
	return match generate() {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => {
			// Nothing more can be done when even this line cannot be written.
			drop(directive(format!("error={error}")));

			return ExitCode::FAILURE;
		}
	};
}

fn generate() -> Result<(), Box<dyn Error>> {
	let output = PathBuf::from(variable("OUT_DIR")?);
	let list = PathBuf::from(variable("CARGO_MANIFEST_DIR")?).join("default-plugins.toml");
	let build = Build::of(&output)?;

	directive(format!("rerun-if-changed={}", list.display()))?;
	directive(format!("rerun-if-env-changed={LOCAL_ARCHIVES}"))?;

	let runner = build.runner()?;
	let release = Release::read(&list)?;
	let archives = Archives::new(build.target.join("default-plugins"), &release.version);
	let local_archives = env::var_os(LOCAL_ARCHIVES).map(PathBuf::from);

	if let Some(folder) = &local_archives {
		directive(format!("warning=jade carries the plugins of {}, and not those of the release", folder.display()))?;
	}

	let mut code = String::from(
		"/// The default plugins, from `default-plugins.toml`. The binary carries the files of each one.\n\
		pub const DEFAULT_PLUGINS: &[EmbeddedPlugin<'static>] = &[\n",
	);

	for plugin in &release.plugins {
		let archive = match &local_archives {
			Some(folder) => folder.join(format!("{}.tar", plugin.identifier)),
			None => archives.get(plugin)?,
		};

		directive(format!("rerun-if-changed={}", archive.display()))?;

		let folder = output.join("default-plugins").join(&plugin.identifier);
		let files = unpack(&archive, &folder)?;

		embed(&mut code, &plugin.identifier, &folder, &files)?;
	}

	code.push_str("];\n\n");

	directive(format!("rerun-if-changed={}", runner.display()))?;
	writeln!(
		code,
		"/// The component that runs the plugins in JavaScript.\npub const RUNNER: &[u8] = include_bytes!({:?});",
		path_text(&runner)?
	)?;

	fs::write(output.join("default_plugins.rs"), code)?;

	return Ok(());
}

/// Writes the plugin in `folder` as an entry of the default plugins.
fn embed(code: &mut String, plugin: &str, folder: &Path, files: &[PathBuf]) -> Result<(), Box<dyn Error>> {
	let manifest = folder.join(MANIFEST);

	writeln!(
		code,
		"\tEmbeddedPlugin {{ name: {plugin:?}, manifest: include_str!({:?}), files: &[",
		path_text(&manifest)?
	)?;

	for file in files.iter().filter(|file| return *file != Path::new(MANIFEST)) {
		let contents = folder.join(file);

		writeln!(
			code,
			"\t\tEmbeddedFile {{ path: {:?}, contents: include_bytes!({:?}) }},",
			path_text(file)?,
			path_text(&contents)?
		)?;
	}

	code.push_str("\t] },\n");

	return Ok(());
}

/// Where this build puts what it makes.
struct Build {
	/// The target directory, which every profile shares.
	target: PathBuf,

	/// The folder of the profile, such as `debug`.
	profile: OsString,
}

impl Build {
	/// Finds them from `OUT_DIR`, which is inside `<target>/[<triple>/]<profile>/build`.
	///
	/// The folder of the profile is the parent of the nearest `build` ancestor. The target directory is above it, or
	/// above the triple in a build with `--target`, and is the one with the runner in it.
	fn of(output: &Path) -> Result<Self, String> {
		let folder = output
			.ancestors()
			.find(|ancestor| return ancestor.file_name().is_some_and(|name| return name == "build"))
			.and_then(Path::parent)
			.ok_or_else(|| return format!("cannot find the profile directory from {}", output.display()))?;

		let target = folder
			.ancestors()
			.skip(1)
			.take(2)
			.find(|ancestor| return ancestor.join(TARGET).is_dir())
			.or_else(|| return folder.parent())
			.ok_or_else(|| return format!("cannot find the target directory from {}", output.display()))?;

		let profile = folder.file_name().ok_or("the profile directory has no name")?;

		return Ok(Self { target: target.to_path_buf(), profile: profile.to_owned() });
	}

	/// The component that `host:runner` leaves in this target directory, for the same profile.
	fn runner(&self) -> Result<PathBuf, String> {
		let runner = self.target.join(TARGET).join(&self.profile).join("jade_runner.wasm");

		if runner.is_file() {
			return Ok(runner);
		}

		return Err(format!(
			"the component of jade-runner is not at {}. Build it first with `devenv tasks run host:runner`",
			runner.display()
		));
	}
}

/// Tells Cargo something, with the instruction format of build scripts.
fn directive(instruction: impl Display) -> io::Result<()> {
	return writeln!(io::stdout().lock(), "cargo::{instruction}");
}

fn variable(name: &str) -> Result<String, String> {
	return env::var(name).map_err(|error| return format!("{name}: {error}"));
}

fn path_text(path: &Path) -> Result<&str, String> {
	return path
		.to_str()
		.ok_or_else(|| return format!("the path {} is not valid UTF-8", path.display()));
}
