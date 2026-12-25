//! The lines that a change of a text keeps, removes and adds.

use similar::ChangeTag;
use similar::DiffableStr as _;
use similar::TextDiff;
use std::iter;

/// The most lines that the host compares, of both texts together. The lines that
/// are the same at the beginning and at the end of the texts do not count.
///
/// The time grows faster than the lines when the texts share many of them in
/// another order. This many take a tenth of a second then, and two million take
/// ten seconds, in which the thread does nothing for any session (T-0186). The
/// bound is a number of lines and no time, so that the same texts give the same
/// result on every machine and at every start.
const MAXIMUM_COMPARED_LINES: usize = 100_000;

/// What a change does to the lines of a text.
#[derive(Debug, PartialEq, Eq)]
pub enum LineDiff<'text> {
	/// Every line of both texts, in the order in which a diff shows them.
	Compared(Vec<(ChangeTag, &'text str)>),

	/// The texts differ in too many lines to compare them. The counts are those of
	/// all these lines, also of the ones that both texts have.
	TooLong { removed: usize, added: usize },
}

impl<'text> LineDiff<'text> {
	/// Compares `old` with `new`, line by line.
	pub fn between(old: &'text str, new: &'text str) -> Self {
		let old = old.tokenize_lines();
		let new = new.tokenize_lines();

		let beginning = common(old.iter(), new.iter());
		let end = common(old[beginning..].iter().rev(), new[beginning..].iter().rev());

		let removed = &old[beginning..old.len() - end];
		let added = &new[beginning..new.len() - end];

		// A text that only grows or only shrinks has nothing to compare.
		let is_compared = !removed.is_empty() && !added.is_empty();

		if is_compared && removed.len() + added.len() > MAXIMUM_COMPARED_LINES {
			return Self::TooLong { removed: removed.len(), added: added.len() };
		}

		let comparison = TextDiff::from_slices(removed, added);

		let changed = comparison
			.ops()
			.iter()
			.flat_map(|operation| return operation.iter_slices(removed, added));

		let runs = iter::once((ChangeTag::Equal, &old[..beginning]))
			.chain(changed)
			.chain(iter::once((ChangeTag::Equal, &old[old.len() - end..])));

		let lines = runs.flat_map(|(tag, run)| return run.iter().map(move |line| return (tag, *line)));

		return Self::Compared(lines.collect());
	}
}

/// How many lines are the same from the start of both on.
fn common<'text>(old: impl Iterator<Item = &'text &'text str>, new: impl Iterator<Item = &'text &'text str>) -> usize {
	return old.zip(new).take_while(|(old, new)| return old == new).count();
}

#[cfg(test)]
mod tests {
	use super::LineDiff;
	use super::MAXIMUM_COMPARED_LINES;
	use similar::ChangeTag;

	fn lines(prefix: &str, count: usize) -> String {
		return (0..count).map(|number| return format!("{prefix}{number}\n")).collect();
	}

	/// The lines of `diff` that `tag` has, or that both texts have.
	fn text_of(diff: &LineDiff<'_>, tag: ChangeTag) -> String {
		let LineDiff::Compared(lines) = diff else {
			panic!("the texts are not compared");
		};

		return lines
			.iter()
			.filter(|(found, _)| return *found == tag || *found == ChangeTag::Equal)
			.map(|(_, line)| return *line)
			.collect();
	}

	#[test]
	fn a_diff_has_every_line_of_both_texts_in_their_order() {
		// Both texts have the same lines in an order of their own, and neither ends with a line feed.
		let old: String = (0..5000).map(|number| return format!("{}\r\n", number * 7 % 90)).collect();
		let new: String = (0..5000).map(|number| return format!("{}\r\n", number * 11 % 90)).collect();
		let (old, new) = (format!("start\n{old}end"), format!("start\n{new}end"));

		let diff = LineDiff::between(&old, &new);

		assert_eq!(text_of(&diff, ChangeTag::Delete), old);
		assert_eq!(text_of(&diff, ChangeTag::Insert), new);
		assert_eq!(diff, LineDiff::between(&old, &new), "the same texts give the same diff");
	}

	#[test]
	fn a_long_text_is_compared_when_few_of_its_lines_differ() {
		let (before, after) = (lines("before", MAXIMUM_COMPARED_LINES), lines("after", MAXIMUM_COMPARED_LINES));
		let old = format!("{before}one\n{after}");
		let new = format!("{before}two\n{after}");

		let LineDiff::Compared(lines) = LineDiff::between(&old, &new) else {
			panic!("two lines differ");
		};

		let changed: Vec<_> = lines.into_iter().filter(|(tag, _)| return *tag != ChangeTag::Equal).collect();

		assert_eq!(changed, [(ChangeTag::Delete, "one\n"), (ChangeTag::Insert, "two\n")]);
	}

	#[test]
	fn a_text_that_only_grows_is_compared_however_long_it_is() {
		let new = format!("one\n{}two\n", lines("added", MAXIMUM_COMPARED_LINES + 1));
		let diff = LineDiff::between("one\ntwo\n", &new);

		assert_eq!(text_of(&diff, ChangeTag::Delete), "one\ntwo\n");
		assert_eq!(text_of(&diff, ChangeTag::Insert), new);
	}

	#[test]
	fn texts_that_differ_in_too_many_lines_are_not_compared() {
		let half = MAXIMUM_COMPARED_LINES / 2;
		let old = format!("same\n{}same\n", lines("old", half));
		let fits = format!("same\n{}same\n", lines("new", half));
		let too_long = format!("same\n{}same\n", lines("new", half + 1));

		assert!(matches!(LineDiff::between(&old, &fits), LineDiff::Compared(_)));
		assert_eq!(LineDiff::between(&old, &too_long), LineDiff::TooLong { removed: half, added: half + 1 });
	}
}
