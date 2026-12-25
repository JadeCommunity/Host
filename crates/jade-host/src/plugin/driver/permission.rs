//! How much of what a permission request approves reaches the person (T-0186).

use crate::line_diff::LineDiff;
use jade_protocol::PermissionContent;
use jade_protocol::ProposedChange;
use jade_protocol::ProposedText;
use similar::ChangeTag;

/// The most bytes that the texts of a request take together.
///
/// About 3000 lines of code, which is more than a person reads before they
/// answer. Every client gets a request again with each snapshot of its session,
/// and the store keeps it.
const MAXIMUM_CONTENT_LENGTH: usize = 128 * 1024;

/// Shortens the contents of a request that take more than
/// [`MAXIMUM_CONTENT_LENGTH`] together. Each one says how much of it is missing,
/// and none goes away, so the person still sees every file that would change.
///
/// A content of a type that this host does not know stays as it came.
pub(super) fn shorten(contents: &mut [PermissionContent]) {
	let mut room = MAXIMUM_CONTENT_LENGTH;

	for content in contents {
		let taken = match content {
			PermissionContent::Change(change) => shorten_change(change, room),
			PermissionContent::Plan(text) | PermissionContent::Arguments(text) => shorten_text(text, room),
			PermissionContent::Unknown(_) => 0,
		};

		room -= taken;
	}
}

/// Shortens `text` to `room` bytes, and returns those that it takes.
fn shorten_text(text: &mut ProposedText, room: usize) -> usize {
	let end = text.text.floor_char_boundary(room);

	add_left_out(&mut text.characters_left_out, cut(&mut text.text, end));

	return end;
}

/// Shortens both texts of `change` to `room` bytes together, and returns those
/// that they take.
fn shorten_change(change: &mut ProposedChange, room: usize) -> usize {
	let mut no_text = String::new();
	let old = change.old_text.as_mut().unwrap_or(&mut no_text);
	let new = &mut change.new_text;

	let (old_end, new_end) = ends(old, new, room);
	let left_out = cut(old, old_end) + cut(new, new_end);

	add_left_out(&mut change.characters_left_out, left_out);

	return old_end + new_end;
}

/// Where to cut `old` and `new` so that they take at most `room` bytes together.
///
/// Two texts end after the last line that fits, in the order in which a diff
/// shows their lines. With a cut of each text on its own, lines at the end of one
/// would have no counterpart in the other, and would look like lines that the
/// change adds or removes. For the same reason nothing stays of two texts that
/// are too long to compare.
fn ends(old: &str, new: &str, room: usize) -> (usize, usize) {
	if old.len() + new.len() <= room {
		return (old.len(), new.len());
	}

	if old.is_empty() || new.is_empty() {
		return (old.floor_char_boundary(room), new.floor_char_boundary(room));
	}

	let LineDiff::Compared(lines) = LineDiff::between(old, new) else {
		return (0, 0);
	};

	let mut old_end = 0;
	let mut new_end = 0;

	for (tag, line) in lines {
		let length = line.len();

		let (old_next, new_next) = match tag {
			ChangeTag::Equal => (old_end + length, new_end + length),
			ChangeTag::Delete => (old_end + length, new_end),
			ChangeTag::Insert => (old_end, new_end + length),
		};

		if old_next + new_next > room {
			break;
		}

		(old_end, new_end) = (old_next, new_next);
	}

	return (old_end, new_end);
}

/// Cuts `text` at `end`, and returns how many characters it lost.
fn cut(text: &mut String, end: usize) -> u64 {
	let left_out = text[end..].chars().count();

	text.truncate(end);

	return left_out as u64;
}

/// Adds to what a plugin left out already.
fn add_left_out(characters_left_out: &mut Option<u64>, more: u64) {
	if more > 0 {
		*characters_left_out = Some(characters_left_out.unwrap_or_default().saturating_add(more));
	}
}

#[cfg(test)]
mod tests {
	use super::MAXIMUM_CONTENT_LENGTH;
	use super::shorten;
	use jade_protocol::ChangeScope;
	use jade_protocol::PermissionContent;
	use jade_protocol::ProposedChange;
	use jade_protocol::ProposedText;

	fn plan(text: &str, characters_left_out: Option<u64>) -> PermissionContent {
		return PermissionContent::Plan(ProposedText { text: text.to_owned(), characters_left_out });
	}

	fn change(old_text: Option<&str>, new_text: &str, characters_left_out: Option<u64>) -> PermissionContent {
		return PermissionContent::Change(ProposedChange {
			path: "/work/notes.txt".to_owned(),
			old_text: old_text.map(str::to_owned),
			new_text: new_text.to_owned(),
			scope: ChangeScope::OnePlace,
			characters_left_out,
		});
	}

	fn shortened(mut contents: Vec<PermissionContent>) -> Vec<PermissionContent> {
		shorten(&mut contents);

		return contents;
	}

	#[test]
	fn contents_that_fit_stay_whole() {
		let half = "a".repeat(MAXIMUM_CONTENT_LENGTH / 2);
		let contents = vec![change(Some("one"), "two", None), change(Some(""), &half, None), plan("Read", Some(3))];

		assert_eq!(shortened(contents.clone()), contents);
	}

	#[test]
	fn a_long_text_says_how_many_characters_are_missing() {
		// Each character takes two bytes, so the room ends inside the last one that would fit.
		let text = format!("a{}", "é".repeat(MAXIMUM_CONTENT_LENGTH));
		let kept = format!("a{}", "é".repeat(MAXIMUM_CONTENT_LENGTH / 2 - 1));
		let missing = MAXIMUM_CONTENT_LENGTH as u64 / 2 + 1;

		assert_eq!(shortened(vec![plan(&text, None)]), [plan(&kept, Some(missing))]);
		assert_eq!(shortened(vec![change(None, &text, None)]), [change(None, &kept, Some(missing))]);
		assert_eq!(shortened(vec![change(Some(&text), "", None)]), [change(Some(&kept), "", Some(missing))]);
		assert_eq!(shortened(vec![plan(&text, Some(5))]), [plan(&kept, Some(missing + 5))], "the plugin left some out");
	}

	#[test]
	fn a_content_without_room_stays_and_says_that_all_of_it_is_missing() {
		let full = "a".repeat(MAXIMUM_CONTENT_LENGTH);
		let contents = vec![plan(&full, None), change(Some("one\n"), "three\n", None), change(Some(""), "", None)];

		assert_eq!(
			shortened(contents),
			[plan(&full, None), change(Some(""), "", Some(10)), change(Some(""), "", None)]
		);
	}

	#[test]
	fn a_change_that_is_too_long_to_compare_shows_nothing_and_says_so() {
		let old: String = (0..60_000).map(|number| return format!("{number}\n")).collect();
		let new: String = (0..60_000).rev().map(|number| return format!("{number}\n")).collect();
		let missing = (old.len() + new.len()) as u64;

		assert_eq!(shortened(vec![change(Some(&old), &new, None)]), [change(Some(""), "", Some(missing))]);
	}

	#[test]
	fn a_long_change_shows_no_line_as_removed_that_stays() {
		let line = |number| return format!("{number:0>99}\n");
		let old: String = (0..2000).map(line).collect();
		let added = "added\n".repeat(50);
		let new = format!("{added}{old}");

		let contents = shortened(vec![change(Some(&old), &new, None)]);

		let [PermissionContent::Change(change)] = contents.as_slice() else {
			panic!("the change stays a change: {contents:?}");
		};

		let kept_old = change.old_text.as_deref().expect("the old text stays");
		let kept = kept_old.len() + change.new_text.len();
		let missing = (old.len() + new.len() - kept) as u64;

		assert!(kept <= MAXIMUM_CONTENT_LENGTH && kept > MAXIMUM_CONTENT_LENGTH - 200, "{kept} bytes");
		assert!(old.starts_with(kept_old) && kept_old.ends_with('\n'));
		assert_eq!(change.new_text, format!("{added}{kept_old}"));
		assert_eq!(change.characters_left_out, Some(missing));
	}
}
