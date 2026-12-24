use crate::Archives;
use crate::Error;
use crate::PinnedPlugin;
use crate::Release;
use crate::unpack;
use std::fs;
use std::fs::File;
use std::path::Path;
use std::path::PathBuf;
use tar::Builder;
use tar::Header;
use tempfile::TempDir;

/// The SHA-256 of the text `an archive`.
const HASH: &str = "9e691d5adacf0e102f203100842ffaba4e2a7dfe3dbd536827d3c0db8c7e88f1";

/// An address where nothing listens.
const NOWHERE: &str = "http://127.0.0.1:1";

/// A folder with a release that has the archive of the plugin `pi`, and a folder for what is downloaded from it.
struct Fixture {
	folder: TempDir,
	pi: PinnedPlugin,
}

impl Fixture {
	fn new() -> Self {
		let folder = tempfile::tempdir().expect("a temporary folder");

		fs::create_dir(folder.path().join("release")).expect("the folder of the release");
		fs::write(folder.path().join("release/pi.tar"), "an archive").expect("the archive");

		return Self { folder, pi: PinnedPlugin { identifier: "pi".to_owned(), sha256: HASH.to_owned() } };
	}

	fn downloads(&self) -> PathBuf {
		return self.folder.path().join("target/default-plugins");
	}

	fn release(&self) -> Archives {
		return Archives::at(self.downloads(), format!("file://{}/release", self.folder.path().display()));
	}

	/// The names of the files that were downloaded.
	fn downloaded(&self) -> Vec<String> {
		return fs::read_dir(self.downloads())
			.expect("the folder of the downloads")
			.map(|entry| return entry.expect("an entry").file_name().into_string().expect("a name in UTF-8"))
			.collect();
	}
}

fn write_archive(path: &Path, files: &[(&str, &str)]) {
	let mut archive = Builder::new(File::create(path).expect("the archive"));

	for (name, contents) in files {
		let mut header = Header::new_ustar();

		header.set_size(contents.len() as u64);
		header.set_mode(0o644);
		archive
			.append_data(&mut header, name, contents.as_bytes())
			.expect("a file of the archive");
	}

	archive.finish().expect("the end of the archive");
}

#[test]
fn archive_that_is_not_here_is_downloaded_and_kept_with_its_hash_in_the_name() {
	let fixture = Fixture::new();

	let path = fixture.release().get(&fixture.pi).expect("the archive is downloaded");

	assert_eq!(fs::read_to_string(&path).expect("the archive"), "an archive");
	assert_eq!(fixture.downloaded(), [format!("pi-{HASH}.tar")]);
}

#[test]
fn archive_that_was_downloaded_before_needs_no_network() {
	let fixture = Fixture::new();
	let path = fixture.release().get(&fixture.pi).expect("the archive is downloaded");

	let without_network = Archives::at(fixture.downloads(), NOWHERE.to_owned());

	assert_eq!(without_network.get(&fixture.pi).expect("the archive is here"), path);
}

#[test]
fn archive_that_cannot_be_downloaded_names_the_plugin_and_the_way_out() {
	let fixture = Fixture::new();
	let error = Archives::at(fixture.downloads(), NOWHERE.to_owned())
		.get(&fixture.pi)
		.expect_err("nothing is there");

	let message = error.to_string();

	assert!(matches!(error, Error::Download { .. }), "{message}");
	assert!(message.contains("the default plugin pi from http://127.0.0.1:1/pi.tar"), "{message}");
	assert!(message.contains("JADE_PLUGIN_ARCHIVES"), "{message}");
	assert_eq!(fixture.downloaded(), [] as [&str; 0]);
}

#[test]
fn archive_with_another_hash_names_the_plugin_and_is_not_kept() {
	let fixture = Fixture::new();
	fs::write(fixture.folder.path().join("release/pi.tar"), "another archive").expect("the archive");

	let error = fixture.release().get(&fixture.pi).expect_err("the hash differs");
	let message = error.to_string();

	assert!(matches!(error, Error::WrongHash { .. }), "{message}");
	assert!(message.contains("the archive of the default plugin pi at file://"), "{message}");
	assert!(message.contains(&format!("pins {HASH}")), "{message}");
	assert_eq!(fixture.downloaded(), [] as [&str; 0]);
}

#[test]
fn archive_that_changed_after_its_download_is_refused() {
	let fixture = Fixture::new();
	let path = fixture.release().get(&fixture.pi).expect("the archive is downloaded");

	fs::write(&path, "another archive").expect("the archive changes");

	let message = fixture.release().get(&fixture.pi).expect_err("the hash differs").to_string();

	assert!(message.contains(&path.display().to_string()), "{message}");
}

#[test]
fn unpacking_gives_the_files_and_leaves_none_of_the_last_time() {
	let folder = tempfile::tempdir().expect("a temporary folder");
	let archive = folder.path().join("pi.tar");
	let unpacked = folder.path().join("pi");

	write_archive(&archive, &[("old.svg", "old")]);
	unpack(&archive, &unpacked).expect("the archive is whole");

	write_archive(&archive, &[("dist/server.js", "export {};"), ("plugin.toml", "identifier = \"pi\"")]);

	let files = unpack(&archive, &unpacked).expect("the archive is whole");

	assert_eq!(files, [Path::new("dist/server.js"), Path::new("plugin.toml")]);
	assert_eq!(fs::read_to_string(unpacked.join("dist/server.js")).expect("the server"), "export {};");
	assert!(!unpacked.join("old.svg").exists());
}

#[test]
fn unpacking_what_is_no_archive_names_it() {
	let folder = tempfile::tempdir().expect("a temporary folder");
	let archive = folder.path().join("pi.tar");

	fs::write(&archive, "x".repeat(1024)).expect("the file");

	let message = unpack(&archive, &folder.path().join("pi"))
		.expect_err("it is no archive")
		.to_string();

	assert!(message.contains(&format!("cannot unpack {}", archive.display())), "{message}");
}

#[test]
fn release_file_gives_the_version_and_the_plugins_and_refuses_what_it_does_not_know() {
	let folder = tempfile::tempdir().expect("a temporary folder");
	let path = folder.path().join("default-plugins.toml");
	let text = format!("version = \"0.1.0\"\n[[plugin]]\nidentifier = \"pi\"\nsha256 = \"{HASH}\"\n");

	fs::write(&path, &text).expect("the file");

	let release = Release::read(&path).expect("the file is valid");

	assert_eq!(release.version, "0.1.0");
	assert_eq!(release.plugins, [PinnedPlugin { identifier: "pi".to_owned(), sha256: HASH.to_owned() }]);

	fs::write(&path, format!("{text}package = \"jade-plugin-pi\"\n")).expect("the file");

	let message = Release::read(&path).expect_err("a member that it does not know").to_string();

	assert!(message.contains(&path.display().to_string()), "{message}");
	assert!(message.contains("package"), "{message}");
}
