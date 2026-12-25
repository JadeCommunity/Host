//! How much of what a permission request approves reaches the person (T-0186).

use super::shortening::MAXIMUM_NAME_LENGTH;
use super::shortening::add_left_out;
use super::shortening::cut;
use super::shortening::shorten_asked;
use super::shortening::shorten_text;
use super::shortening::shorten_words;
use crate::line_diff::LineDiff;
use jade_protocol::PermissionContent;
use jade_protocol::PermissionRequest;
use jade_protocol::ProposedChange;
use similar::ChangeTag;

/// The most bytes that the texts of a request take together.
///
/// About 3000 lines of code, which is more than a person reads before they
/// answer. Every client gets a request again with each snapshot of its session,
/// and the store keeps it.
const MAXIMUM_CONTENT_LENGTH: usize = 128 * 1024;

/// The most answers that a request offers. An agent offers a handful.
const MAXIMUM_ANSWERS: usize = 100;

/// The most changes, plans and arguments of a request together. A change of a
/// whole project can have hundreds of files.
const MAXIMUM_CONTENTS: usize = 1000;

/// The most bytes of the path of a proposed change. Linux opens no longer one, and
/// macOS stops at 1 KiB.
const MAXIMUM_PATH_LENGTH: usize = 4 * 1024;

/// Keeps `request` within what a request carries. Each text that is too long says
/// how much of it is missing.
///
/// An answer keeps its identifier, its kind and its place, whatever its name
/// loses, so it does what the agent offered.
///
/// # Errors
///
/// Refuses what the person could not judge without its end:
///
/// - more than [`MAXIMUM_ANSWERS`], because they would choose among others than
///   the agent offered, and the one that refuses can be the last;
/// - more than [`MAXIMUM_CONTENTS`], because they would allow what they never saw;
/// - a path of more than [`MAXIMUM_PATH_LENGTH`], because a path that is cut is
///   the path of another file.
pub(super) fn bound(request: &mut PermissionRequest) -> Result<(), String> {
	let answers = request.options.len();

	if answers > MAXIMUM_ANSWERS {
		return Err(format!(
			"the permission request offers {answers} answers, and a request takes at most {MAXIMUM_ANSWERS}"
		));
	}

	let contents = request.content.len();

	if contents > MAXIMUM_CONTENTS {
		return Err(format!(
			"the permission request has {contents} contents, and a request takes at most {MAXIMUM_CONTENTS}"
		));
	}

	if let Some(length) = request
		.content
		.iter()
		.filter_map(path_length)
		.find(|length| return *length > MAXIMUM_PATH_LENGTH)
	{
		return Err(format!(
			"the permission request has a change of a path of {length} bytes, and a path has at most \
			 {MAXIMUM_PATH_LENGTH}"
		));
	}

	shorten_asked(&mut request.title, request.detail.as_mut(), &mut request.characters_left_out);

	for option in &mut request.options {
		add_left_out(&mut option.characters_left_out, shorten_words(&mut option.name, MAXIMUM_NAME_LENGTH));
	}

	shorten(&mut request.content);

	return Ok(());
}

/// The bytes of the path that `content` changes, when it is a change.
const fn path_length(content: &PermissionContent) -> Option<usize> {
	return match content {
		PermissionContent::Change(change) => Some(change.path.len()),
		_ => None,
	};
}

/// Shortens the contents of a request that take more than
/// [`MAXIMUM_CONTENT_LENGTH`] together. Each one says how much of it is missing,
/// and none goes away, so the person still sees every file that would change.
///
/// A content of a type that this host does not know stays as it came.
fn shorten(contents: &mut [PermissionContent]) {
	let mut room = MAXIMUM_CONTENT_LENGTH;

	for content in contents {
		let taken = match content {
			PermissionContent::Change(change) => shorten_change(change, room),
			PermissionContent::Plan(text) | PermissionContent::Arguments(text) => {
				shorten_text(&mut text.text, &mut text.characters_left_out, room)
			}
			PermissionContent::Unknown(_) => 0,
		};

		room -= taken;
	}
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

#[cfg(test)]
mod tests {
	use super::MAXIMUM_ANSWERS;
	use super::MAXIMUM_CONTENT_LENGTH;
	use super::MAXIMUM_CONTENTS;
	use super::MAXIMUM_PATH_LENGTH;
	use super::bound;
	use super::shorten;
	use crate::plugin::driver::shortening::MAXIMUM_ASKED_LENGTH;
	use crate::plugin::driver::shortening::MAXIMUM_COMMAND_LENGTH;
	use crate::plugin::driver::shortening::MAXIMUM_NAME_LENGTH;
	use jade_protocol::ChangeScope;
	use jade_protocol::PermissionContent;
	use jade_protocol::PermissionOption;
	use jade_protocol::PermissionOptionIdentifier;
	use jade_protocol::PermissionOptionKind;
	use jade_protocol::PermissionRequest;
	use jade_protocol::PermissionRequestIdentifier;
	use jade_protocol::PermissionRequestStatus;
	use jade_protocol::ProposedChange;
	use jade_protocol::ProposedText;

	fn request(title: &str, options: Vec<PermissionOption>) -> PermissionRequest {
		return PermissionRequest {
			identifier: PermissionRequestIdentifier::new("request"),
			tool_call: None,
			title: title.to_owned(),
			detail: None,
			characters_left_out: None,
			content: Vec::new(),
			options,
			status: PermissionRequestStatus::Pending,
			selected_option: None,
			answered_by: None,
		};
	}

	fn option(identifier: &str, name: &str, kind: PermissionOptionKind) -> PermissionOption {
		return PermissionOption {
			identifier: PermissionOptionIdentifier::new(identifier),
			name: name.to_owned(),
			kind,
			characters_left_out: None,
		};
	}

	/// `text` without its end, as the host keeps it in `room` bytes.
	fn cut_to(text: &str, room: usize) -> String {
		return format!("{}…", &text[..room - '…'.len_utf8()]);
	}

	#[test]
	fn a_request_for_the_longest_command_stays_whole() {
		let command = "a".repeat(MAXIMUM_COMMAND_LENGTH);
		let answers = vec![option("allow", &"b".repeat(MAXIMUM_NAME_LENGTH), PermissionOptionKind::AllowOnce)];

		let whole = PermissionRequest {
			detail: Some("c".repeat(MAXIMUM_ASKED_LENGTH)),
			..request(&format!("Run {command}"), answers)
		};

		let mut bounded = whole.clone();

		assert_eq!(bound(&mut bounded), Ok(()));
		assert_eq!(bounded, whole);
	}

	#[test]
	fn a_long_title_and_a_long_detail_say_how_much_is_missing() {
		let long = "a".repeat(MAXIMUM_ASKED_LENGTH + 10);
		let kept = cut_to(&long, MAXIMUM_ASKED_LENGTH);

		let mut asked = PermissionRequest { detail: Some(long.clone()), ..request(&long, Vec::new()) };

		assert_eq!(bound(&mut asked), Ok(()));
		assert_eq!((asked.title, asked.detail), (kept.clone(), Some(kept)));
		assert_eq!(asked.characters_left_out, Some(26), "each of them loses 13 characters");

		let mut asked = PermissionRequest { characters_left_out: Some(5), ..request(&long, Vec::new()) };

		assert_eq!(bound(&mut asked), Ok(()));
		assert_eq!(asked.characters_left_out, Some(18), "the plugin left some out");
	}

	#[test]
	fn an_answer_with_a_long_name_still_does_what_the_agent_offered() {
		let long = format!("Reject {}", "a".repeat(MAXIMUM_NAME_LENGTH));

		let mut asked = request(
			"Run ls",
			vec![
				option("allow", "Allow", PermissionOptionKind::AllowOnce),
				option("always", &long, PermissionOptionKind::AllowAlways),
				option("reject", &long, PermissionOptionKind::RejectOnce),
			],
		);

		let shortened = |identifier, kind| {
			return PermissionOption {
				characters_left_out: Some(10),
				..option(identifier, &cut_to(&long, MAXIMUM_NAME_LENGTH), kind)
			};
		};

		assert_eq!(bound(&mut asked), Ok(()));

		assert_eq!(
			asked.options,
			[
				option("allow", "Allow", PermissionOptionKind::AllowOnce),
				shortened("always", PermissionOptionKind::AllowAlways),
				shortened("reject", PermissionOptionKind::RejectOnce),
			]
		);
	}

	#[test]
	fn a_request_with_too_many_answers_is_refused_and_loses_none() {
		let answers = |count: usize| {
			return (0..count)
				.map(|index| return option(&index.to_string(), "Allow", PermissionOptionKind::AllowOnce))
				.collect();
		};

		assert_eq!(bound(&mut request("Run ls", answers(MAXIMUM_ANSWERS))), Ok(()));

		assert_eq!(
			bound(&mut request("Run ls", answers(MAXIMUM_ANSWERS + 1))),
			Err("the permission request offers 101 answers, and a request takes at most 100".to_owned())
		);
	}

	#[test]
	fn a_request_with_too_many_contents_is_refused_and_loses_none() {
		let changing = |count: usize| {
			return PermissionRequest {
				content: vec![change(None, "one", None); count],
				..request("Edit", Vec::new())
			};
		};

		let mut whole = changing(MAXIMUM_CONTENTS);

		assert_eq!(bound(&mut whole), Ok(()));
		assert_eq!(whole, changing(MAXIMUM_CONTENTS));

		assert_eq!(
			bound(&mut changing(MAXIMUM_CONTENTS + 1)),
			Err("the permission request has 1001 contents, and a request takes at most 1000".to_owned())
		);
	}

	#[test]
	fn a_path_is_whole_or_the_request_is_refused() {
		let changing = |path: String| {
			let long = PermissionContent::Change(ProposedChange {
				path,
				old_text: None,
				new_text: "one".to_owned(),
				scope: ChangeScope::WholeFile,
				characters_left_out: None,
			});

			// The change that a person would read last.
			return PermissionRequest {
				content: vec![change(None, "one", None), plan("Read", None), long],
				..request("Edit", Vec::new())
			};
		};

		let path = format!("/{}", "é".repeat(MAXIMUM_PATH_LENGTH / 2 - 1));
		let longest = format!("{path}a");

		assert_eq!(longest.len(), MAXIMUM_PATH_LENGTH);

		let mut whole = changing(longest.clone());

		assert_eq!(bound(&mut whole), Ok(()));
		assert_eq!(whole, changing(longest));

		assert_eq!(
			bound(&mut changing(format!("{path}é"))),
			Err("the permission request has a change of a path of 4097 bytes, and a path has at most 4096".to_owned())
		);
	}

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
