//! How a text names a file, so that both agents read it (T-0168).

use super::TestResult;
use super::assert_round_trip;
use super::samples;
use crate::FileKind;
use crate::ProjectIdentifier;
use crate::ProjectSearchFilesParameters;
use crate::SessionSearchFilesParameters;
use crate::mention_text;

fn text(path: &str) -> Option<String> {
	return mention_text(path, &FileKind::File);
}

#[test]
fn a_search_of_files_comes_back_the_same() -> TestResult {
	let query = || return "main source".to_owned();

	assert_round_trip(&SessionSearchFilesParameters { session: samples::session_identifier(), query: query() })?;
	assert_round_trip(&ProjectSearchFilesParameters { project: ProjectIdentifier::new("project"), query: query() })?;

	return assert_round_trip(&samples::file_search_result());
}

#[test]
fn a_plain_path_follows_the_sign() {
	assert_eq!(text("source/main.rs").as_deref(), Some("@source/main.rs"));
	assert_eq!(text(".github/work_flows-2").as_deref(), Some("@.github/work_flows-2"));
	assert_eq!(text("/work/project/README").as_deref(), Some("@/work/project/README"));
}

#[test]
fn a_folder_ends_with_a_slash() {
	assert_eq!(mention_text("source", &FileKind::Folder).as_deref(), Some("@source/"));
	assert_eq!(mention_text("my notes", &FileKind::Folder).as_deref(), Some("@\"my notes/\""));
}

#[test]
fn a_path_that_a_sentence_would_cut_stands_in_quotation_marks() {
	for path in ["my notes.md", "app/[id].ts", "ação.md", "a,b", "main.rs#L10", "ends-with-", "~/x"] {
		assert_eq!(text(path), Some(format!("@\"{path}\"")), "{path}");
	}
}

#[test]
fn a_path_that_no_text_can_name_has_no_mention() {
	for path in ["", "a\"b", "a\nb"] {
		assert_eq!(text(path), None, "{path:?}");
	}
}
