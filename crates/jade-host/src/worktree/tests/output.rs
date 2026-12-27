use crate::worktree::Output;
use jade_protocol::WORKTREE_OUTPUT_LIMIT;
use jade_protocol::WorktreeOutput;

#[test]
fn an_output_that_fits_is_whole() {
	let output = Output::default();

	output.add(b"one\ntw");
	output.add(b"o\n");

	assert_eq!(output.text(), WorktreeOutput { text: "one\ntwo\n".to_owned(), truncated: false });
}

#[test]
fn a_longer_output_keeps_its_end_from_a_whole_line_on() {
	let output = Output::default();
	let line = "0123456789\n";

	for _ in 0..=WORKTREE_OUTPUT_LIMIT / line.len() {
		output.add(line.as_bytes());
	}

	let WorktreeOutput { text, truncated } = output.text();

	assert!(truncated);
	assert!(text.len() > WORKTREE_OUTPUT_LIMIT - line.len() && text.len() <= WORKTREE_OUTPUT_LIMIT);
	assert!(text.lines().all(|kept| return kept == line.trim_end()));
}

#[test]
fn bytes_that_are_no_text_do_not_make_the_output_longer_than_its_limit() {
	let output = Output::default();
	output.add(&vec![0xff; WORKTREE_OUTPUT_LIMIT]);

	assert!(output.text().text.len() <= WORKTREE_OUTPUT_LIMIT);
}

#[test]
fn the_last_lines_are_what_a_person_would_see() {
	let output = Output::default();
	output.add(b"10%\r50%\r100%\r\n\n  \nfatal: no room\n");

	assert_eq!(output.last_lines(), ["100%", "fatal: no room"]);
}
