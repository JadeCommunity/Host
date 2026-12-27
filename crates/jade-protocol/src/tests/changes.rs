//! The views, the marks on the sessions and the changes of one (T-0242).

use super::assert_round_trip;
use super::round_trip::assert_covers;
use super::samples;
use crate::ChangedContent;
use crate::ChangedFile;
use crate::ChangedFiles;
use crate::ChangedRepository;
use crate::ChangesAnswer;
use crate::ChangesParameters;
use crate::ChangesReadFileParameters;
use crate::ChangesReadFileResult;
use crate::ChangesSnapshot;
use crate::Comparison;
use crate::FileChange;
use crate::FilePatch;
use crate::NoPatch;
use crate::PluginIdentifier;
use crate::Update;
use crate::View;
use crate::ViewKind;
use serde_json::json;
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

fn parameters() -> ChangesParameters {
	return ChangesParameters {
		plugin: PluginIdentifier::new("git"),
		session: samples::session_identifier(),
		comparison: Comparison::MainBranch,
	};
}

#[test]
fn the_requests_about_changes_come_back_the_same() -> TestResult {
	assert_round_trip(&parameters())?;

	let request = ChangesReadFileParameters {
		changes: parameters(),
		repository: "/project".to_owned(),
		path: "src/new.rs".to_owned(),
		old_path: None,
	};

	assert_eq!(
		serde_json::to_value(&request)?,
		json!({
			"plugin": "git", "session": samples::session_identifier(), "comparison": "mainBranch",
			"repository": "/project", "path": "src/new.rs",
		})
	);

	assert_round_trip(&request)?;

	return assert_round_trip(&ChangesReadFileParameters { old_path: Some("src/old.rs".to_owned()), ..request });
}

#[test]
fn every_content_of_a_changed_file_comes_back_the_same() -> TestResult {
	let contents = [
		ChangedContent::Patch(FilePatch { patch: "@@ -1 +1 @@\n-one\n+two\n".to_owned() }),
		ChangedContent::Binary(NoPatch {}),
		ChangedContent::TooLarge(NoPatch {}),
		ChangedContent::Gone(NoPatch {}),
		ChangedContent::Unknown(samples::unknown_variant("image")),
	];

	assert_covers(contents.iter().map(ChangedContent::tag), ChangedContent::KNOWN);

	for content in contents {
		assert_round_trip(&ChangesReadFileResult { content })?;
	}

	return Ok(());
}

#[test]
fn a_view_and_a_comparison_of_a_later_version_are_kept() -> TestResult {
	let view: View = serde_json::from_value(json!({ "plugin": "devices", "kind": "screen", "name": "Devices" }))?;

	assert_eq!(view.kind, ViewKind::Unknown("screen".to_owned()));
	assert_eq!(serde_json::from_value::<Comparison>(json!("lastTurn"))?, Comparison::Unknown("lastTurn".to_owned()));

	return Ok(());
}

#[test]
fn an_answer_can_have_the_marks_alone() -> TestResult {
	let answer: ChangesAnswer = serde_json::from_value(json!({ "marks": { "linesAdded": 1, "linesRemoved": 0 } }))?;

	assert_eq!(answer.repositories, []);
	assert_eq!(
		answer
			.marks
			.map(|marks| return (marks.lines_added, marks.branch, marks.worktrees)),
		Some((1, None, 0))
	);

	return Ok(());
}

/// Every change of a file sends the list again, so it has to stay small.
#[test]
fn a_list_of_201_files_takes_less_than_32_kilobytes() -> TestResult {
	let files: Vec<ChangedFile> = (0..201)
		.map(|index| {
			return ChangedFile {
				path: format!("crates/jade-host/src/session_store/tests/scenario-{index}.rs"),
				old_path: None,
				change: FileChange::Modified,
				lines_added: 120,
				lines_removed: 14,
				binary: false,
			};
		})
		.collect();

	let edited = ChangedFiles { files, count: 201, lines_added: 24_120, lines_removed: 2814 };
	let [repository, _] = samples::changed_repositories();
	let repositories = Some(vec![ChangedRepository { edited, others: None, ..repository }]);
	let snapshot = Update::ChangesSnapshot(ChangesSnapshot { repositories, problem: None });
	let length = serde_json::to_string(&snapshot)?.len();

	assert!((24_000..32 * 1024).contains(&length), "{length} bytes");

	return Ok(());
}
