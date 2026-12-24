//! Downloads the default plugins ahead of a build of `jade`, which then needs no network.
//!
//! ```sh
//! jade-default-plugins <default-plugins.toml> <target directory>/default-plugins
//! ```

use jade_default_plugins::Archives;
use jade_default_plugins::Error;
use jade_default_plugins::Release;
use std::env;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
	let parameters: Vec<String> = env::args().skip(1).collect();

	let [release, folder] = parameters.as_slice() else {
		eprintln!("name default-plugins.toml and the folder for the archives");

		return ExitCode::FAILURE;
	};

	return match download(Path::new(release), folder) {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("{error}");

			ExitCode::FAILURE
		}
	};
}

fn download(release: &Path, folder: &str) -> Result<(), Error> {
	let release = Release::read(release)?;
	let archives = Archives::new(folder, &release.version);

	return release
		.plugins
		.iter()
		.try_for_each(|plugin| return archives.get(plugin).map(drop));
}
