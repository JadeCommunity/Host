use crate::Error;
use crate::PinnedPlugin;
use sha2::Digest;
use sha2::Sha256;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::process::Command;

/// Where the releases of Plugins are.
const RELEASES: &str = "https://github.com/JadeCommunity/Plugins/releases/download";

/// The archives of a release. A folder keeps those that were downloaded.
#[derive(Debug, Clone)]
pub struct Archives {
	folder: PathBuf,

	/// The address of the folder of the release.
	address: String,
}

impl Archives {
	/// The archives of the release `version`, which `folder` keeps.
	#[must_use]
	pub fn new(folder: impl Into<PathBuf>, version: &str) -> Self {
		return Self::at(folder, format!("{RELEASES}/v{version}"));
	}

	/// The archives of the release at `address`, which the tests have on the disk.
	pub(crate) fn at(folder: impl Into<PathBuf>, address: String) -> Self {
		return Self { folder: folder.into(), address };
	}

	/// The path of the archive of `plugin`, which has the hash that is pinned. It is downloaded when it is not here.
	///
	/// # Errors
	///
	/// Fails when the archive has another hash, and when it is not here and cannot be downloaded.
	pub fn get(&self, plugin: &PinnedPlugin) -> Result<PathBuf, Error> {
		// The name has the hash, so a new release leaves the archives of the last one alone.
		let path = self.folder.join(format!("{}-{}.tar", plugin.identifier, plugin.sha256));

		if path.is_file() {
			check(plugin, &path, &path.display().to_string())?;

			return Ok(path);
		}

		fs::create_dir_all(&self.folder).map_err(|source| return Error::io("create", &self.folder, source))?;

		// Another build can download the same archive. Each one writes a file of its own, and the last one stays.
		let incoming = self.folder.join(format!("{}-{}.incoming", plugin.identifier, process::id()));

		return match self.download(plugin, &incoming) {
			Ok(()) => fs::rename(&incoming, &path)
				.map(|()| return path.clone())
				.map_err(|source| return Error::io("write", &path, source)),
			Err(error) => {
				// There is no file when curl got nothing.
				let _ = fs::remove_file(&incoming);

				Err(error)
			}
		};
	}

	/// Downloads the archive of `plugin` to `path`, and checks it.
	///
	/// It runs curl, which macOS and the runners of CI have. A client in Rust would add a TLS library to every build.
	fn download(&self, plugin: &PinnedPlugin, path: &Path) -> Result<(), Error> {
		let address = format!("{}/{}.tar", self.address, plugin.identifier);
		let failure = |reason: String| {
			return Error::Download { plugin: plugin.identifier.clone(), address: address.clone(), reason };
		};

		let output = Command::new("curl")
			.args(["--fail", "--silent", "--show-error", "--location", "--retry", "3", "--output"])
			.arg(path)
			.arg(&address)
			.output()
			.map_err(|error| return failure(format!("curl does not run: {error}")))?;

		if !output.status.success() {
			return Err(failure(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
		}

		return check(plugin, path, &address);
	}
}

/// Checks the hash of the archive at `path`. `place` says to the person where it is from.
fn check(plugin: &PinnedPlugin, path: &Path, place: &str) -> Result<(), Error> {
	let contents = fs::read(path).map_err(|source| return Error::io("read", path, source))?;

	let found = Sha256::digest(contents).iter().fold(String::new(), |mut text, byte| {
		// Writing to a text never fails.
		let _ = write!(text, "{byte:02x}");

		return text;
	});

	if found == plugin.sha256 {
		return Ok(());
	}

	return Err(Error::WrongHash {
		plugin: plugin.identifier.clone(),
		place: place.to_owned(),
		found,
		pinned: plugin.sha256.clone(),
	});
}
