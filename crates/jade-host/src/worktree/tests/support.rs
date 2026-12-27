use std::fs;
use std::path::Path;
use std::process::Command;

/// Runs git in `folder`, and returns what it printed. The configuration of the person has no
/// say.
pub fn git(folder: &Path, arguments: &[&str]) -> String {
	let output = Command::new("git")
		.args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"])
		.args(arguments)
		.current_dir(folder)
		.env("GIT_CONFIG_GLOBAL", "/dev/null")
		.env("GIT_CONFIG_NOSYSTEM", "1")
		.output()
		.expect("git runs");

	assert!(output.status.success(), "git {arguments:?}: {}", String::from_utf8_lossy(&output.stderr));

	return String::from_utf8(output.stdout).expect("git prints text").trim().to_owned();
}

/// Makes a repository in `folder` with the branch `main` and no commit.
pub fn empty_repository(folder: &Path) {
	fs::create_dir_all(folder).expect("the folder of the repository");
	git(folder, &["init", "--quiet", "--initial-branch", "main"]);
}

/// Makes a repository in `folder` with one commit, which has the file `folder/file.txt`.
pub fn repository(folder: &Path) {
	empty_repository(folder);
	fs::create_dir_all(folder.join("folder")).expect("a folder in the repository");
	fs::write(folder.join("folder/file.txt"), "text\n").expect("a file in the repository");
	git(folder, &["add", "."]);
	git(folder, &["commit", "--quiet", "--message", "First"]);
}
