use jade_protocol::ContentBlock;
use jade_protocol::Session;
use jade_protocol::TextContent;
use std::borrow::Cow;

/// How many characters of a prompt a title keeps, before the ellipsis that
/// shows a cut.
const MAXIMUM_LENGTH: usize = 60;

/// The fewest characters that a fence of a Markdown code block has.
const MINIMUM_FENCE: usize = 3;

/// The title of a session whose first prompt is one image, in the language of
/// the host.
const ONE_IMAGE: &str = "Image";

/// What follows the count in the title for several images.
const SEVERAL_IMAGES: &str = " images";

/// The title that `prompt` gives `session`, when the session needs one.
///
/// A prompt with only images says how many there are, and the next prompt with a
/// text takes the place of that (T-0022).
pub(super) fn title_for(session: &Session, prompt: &[ContentBlock]) -> Option<String> {
	if is_untitled(session) {
		return title_of_prompt(prompt).or_else(|| return title_of_images(prompt));
	}

	return session
		.title
		.as_deref()
		.is_some_and(counts_images)
		.then(|| return title_of_prompt(prompt))
		.flatten();
}

/// Whether `session` has no title to show.
pub(super) fn is_untitled(session: &Session) -> bool {
	return session.title.as_deref().is_none_or(is_blank);
}

/// Whether `title` shows nothing.
pub(super) fn is_blank(title: &str) -> bool {
	return title.trim().is_empty();
}

fn title_of_images(prompt: &[ContentBlock]) -> Option<String> {
	let count = prompt
		.iter()
		.filter(|block| return matches!(block, ContentBlock::Image(_)))
		.count();

	return match count {
		0 => None,
		1 => Some(ONE_IMAGE.to_owned()),
		count => Some(format!("{count}{SEVERAL_IMAGES}")),
	};
}

/// Whether `title` comes from [`title_of_images`].
fn counts_images(title: &str) -> bool {
	return title == ONE_IMAGE
		|| title
			.strip_suffix(SEVERAL_IMAGES)
			.is_some_and(|count| return count.parse::<usize>().is_ok());
}

/// The title that a prompt gives its session (T-0153): its first line with a
/// letter or a digit, without the Markdown marks before it. A line of a code
/// block counts only when no line outside one does. A slash command is a line
/// like any other.
///
/// A longer line is cut at the end of a word. The cut falls inside a word that
/// takes more than half of the title, as in text without spaces.
fn title_of_prompt(prompt: &[ContentBlock]) -> Option<String> {
	let mut code = None;

	for block in prompt {
		let ContentBlock::Text(text) = block else {
			continue;
		};

		let mut fence = None;
		let text = with_names(text);

		for line in text.lines().map(str::trim) {
			if let Some(opening) = fence {
				if closes(line, opening) {
					fence = None;

					continue;
				}

				code = code.or_else(|| return says_something(line).then(|| return shorten(line)));

				continue;
			}

			fence = opening_fence(line);

			if fence.is_none() && says_something(line) {
				return Some(shorten(without_marks(line)));
			}
		}
	}

	return code;
}

/// The text with the name of each file that it mentions in the place of the path, which
/// can take all of a title (T-0168).
fn with_names(text: &TextContent) -> Cow<'_, str> {
	if text.mentions.is_empty() {
		return Cow::Borrowed(&text.text);
	}

	let units: Vec<u16> = text.text.encode_utf16().collect();
	let mut named = String::with_capacity(text.text.len());
	let mut end = 0;

	for mention in &text.mentions {
		let name = mention.path.rsplit('/').next().unwrap_or_default();

		named.push_str(&String::from_utf16_lossy(units.get(end..mention.start).unwrap_or_default()));
		named.push('@');
		named.push_str(name);
		end = mention.end;
	}

	named.push_str(&String::from_utf16_lossy(units.get(end..).unwrap_or_default()));

	return Cow::Owned(named);
}

fn says_something(line: &str) -> bool {
	return line.chars().any(char::is_alphanumeric);
}

/// The fence that `line` opens a code block with. Backticks after the fence
/// make the line text with code in it.
fn opening_fence(line: &str) -> Option<&str> {
	let mark = line.chars().next().filter(|mark| return matches!(mark, '`' | '~'))?;
	let rest = line.trim_start_matches(mark);
	let fence = &line[..line.len() - rest.len()];

	return (fence.len() >= MINIMUM_FENCE && !(mark == '`' && rest.contains(mark))).then_some(fence);
}

/// Whether `line` closes the code block that `opening` opened: only the same
/// mark, at least as many times.
fn closes(line: &str, opening: &str) -> bool {
	return line
		.strip_prefix(opening)
		.is_some_and(|rest| return rest.chars().all(|mark| return opening.starts_with(mark)));
}

/// `line` without the marks of a heading, a quote or a list before its text.
fn without_marks(mut line: &str) -> &str {
	loop {
		let rest = line.strip_prefix('>').or_else(|| {
			let rest = line.strip_prefix(['-', '*', '+']).unwrap_or_else(|| {
				return line.trim_start_matches('#');
			});

			return (rest.len() < line.len() && rest.starts_with(char::is_whitespace)).then_some(rest);
		});

		let Some(rest) = rest else {
			return line;
		};

		line = rest.trim_start();
	}
}

/// The words of `line` with one space between them, as many as fit.
fn shorten(line: &str) -> String {
	let mut title = String::new();
	let mut length = 0;

	let words = line
		.split(|character: char| return character.is_whitespace() || character.is_control())
		.filter(|word| return !word.is_empty());

	for word in words {
		if length > 0 {
			title.push(' ');
			length += 1;
		}

		let room = MAXIMUM_LENGTH.saturating_sub(length);

		let Some((end, _)) = word.char_indices().nth(room) else {
			title.push_str(word);
			length += word.chars().count();

			continue;
		};

		if length <= MAXIMUM_LENGTH / 2 {
			title.push_str(&word[..end]);
		}

		title.truncate(title.trim_end().len());
		title.push('…');

		break;
	}

	return title;
}

#[cfg(test)]
mod tests {
	use super::title_for;
	use super::title_of_prompt;
	use jade_protocol::AgentIdentifier;
	use jade_protocol::ContentBlock;
	use jade_protocol::FileKind;
	use jade_protocol::FileMention;
	use jade_protocol::ImageContent;
	use jade_protocol::ImageIdentifier;
	use jade_protocol::ImageMediaType;
	use jade_protocol::Session;
	use jade_protocol::SessionIdentifier;
	use jade_protocol::SessionState;
	use jade_protocol::TextContent;
	use jade_protocol::Timestamp;

	fn title(prompt: &str) -> Option<String> {
		return title_of_prompt(&[ContentBlock::Text(TextContent::new(prompt))]);
	}

	#[test]
	fn a_mention_gives_the_name_of_its_file() {
		let text = "🙂 Read @source/deep/main.rs and @source/other/ now";

		let mentions = vec![
			FileMention { path: "source/deep/main.rs".to_owned(), kind: FileKind::File, start: 8, end: 28 },
			FileMention { path: "source/other".to_owned(), kind: FileKind::Folder, start: 33, end: 47 },
		];

		let prompt = [ContentBlock::Text(TextContent { text: text.to_owned(), mentions })];

		assert_eq!(title_of_prompt(&prompt).as_deref(), Some("🙂 Read @main.rs and @other now"));
	}

	fn image() -> ContentBlock {
		return ContentBlock::Image(ImageContent {
			image: ImageIdentifier::new("image"),
			media_type: ImageMediaType::Png,
			length: 1,
			width: 1,
			height: 1,
		});
	}

	fn text(text: &str) -> ContentBlock {
		return ContentBlock::Text(TextContent::new(text));
	}

	fn titled(title: Option<&str>) -> Session {
		return Session {
			identifier: SessionIdentifier::new("session"),
			agent: AgentIdentifier::new("agent"),
			agent_session: None,
			project: None,
			parent: None,
			title: title.map(str::to_owned),
			state: SessionState::Active,
			waiting_for_person: false,
			settles_after_turn: false,
			queue_paused: false,
			woken_too_often: false,
			error: None,
			created_at: Timestamp(0),
			updated_at: Timestamp(0),
			lines_added: 0,
			lines_removed: 0,
			worktrees: Vec::new(),
		};
	}

	#[test]
	fn a_prompt_with_only_images_says_how_many_there_are() {
		let cases = [
			(vec![image()], "Image"),
			(vec![image(), image()], "2 images"),
			(vec![image(), text("👍")], "Image"),
			(vec![image(), text("Fix the list")], "Fix the list"),
		];

		for (prompt, expected) in cases {
			assert_eq!(title_for(&titled(None), &prompt).as_deref(), Some(expected), "{prompt:?}");
		}
	}

	#[test]
	fn a_text_takes_the_place_of_a_title_that_counts_images() {
		let fix = [text("Fix the list")];

		for title in ["Image", "2 images"] {
			assert_eq!(title_for(&titled(Some(title)), &fix).as_deref(), Some("Fix the list"));
			assert_eq!(title_for(&titled(Some(title)), &[image()]), None);
			assert_eq!(title_for(&titled(Some(title)), &[text("👍")]), None);
		}

		for title in ["The jumping list", "Images", "Many images"] {
			assert_eq!(title_for(&titled(Some(title)), &fix), None);
		}
	}

	#[test]
	fn a_title_is_the_first_line_that_says_something() {
		let cases = [
			("Fix the list", "Fix the list"),
			("Fix the list\nIt jumps when I scroll.", "Fix the list"),
			("\n \t\r\n  Fix\tthe   list  \r\nmore", "Fix the list"),
			("---\n👍\n...\nFix the list", "Fix the list"),
			("修复列表\n更多", "修复列表"),
			("/review src/main.rs", "/review src/main.rs"),
			("/init", "/init"),
			("Fix\u{1b}[31m it", "Fix [31m it"),
		];

		for (prompt, expected) in cases {
			assert_eq!(title(prompt).as_deref(), Some(expected), "{prompt:?}");
		}
	}

	#[test]
	fn a_title_leaves_out_the_markdown_marks_before_the_text() {
		let cases = [
			("# Fix the list", "Fix the list"),
			("###\tFix the list", "Fix the list"),
			("#\n\nFix the list", "Fix the list"),
			("> - Fix the list", "Fix the list"),
			("* Fix the list", "Fix the list"),
			("#123 is broken", "#123 is broken"),
			("-v does nothing", "-v does nothing"),
			("**Fix** the list", "**Fix** the list"),
		];

		for (prompt, expected) in cases {
			assert_eq!(title(prompt).as_deref(), Some(expected), "{prompt:?}");
		}
	}

	#[test]
	fn a_title_prefers_the_text_around_a_code_block() {
		let cases = [
			("```rust\nfn main() {}\n```\nWhy does this fail?", "Why does this fail?"),
			("~~~\n```\ncode\n~~~~\nExplain it", "Explain it"),
			("````\n```\ncode\n````\nExplain it", "Explain it"),
			("```rust\n\n# [test]\nfn main() {}\n```", "# [test]"),
			("```\nerror: it never closes", "error: it never closes"),
			("```cargo test``` fails", "```cargo test``` fails"),
		];

		for (prompt, expected) in cases {
			assert_eq!(title(prompt).as_deref(), Some(expected), "{prompt:?}");
		}
	}

	#[test]
	fn a_prompt_without_a_letter_or_a_digit_gives_no_title() {
		for prompt in ["", " \n\t", "👍", "?!", "```\n```", "\u{200b}"] {
			assert_eq!(title(prompt), None, "{prompt:?}");
		}

		assert_eq!(title_of_prompt(&[]), None);
	}

	#[test]
	fn a_long_line_is_cut_at_the_end_of_a_word() {
		let fits = "a".repeat(29) + " " + &"b".repeat(30);

		assert_eq!(title(&fits).as_deref(), Some(fits.as_str()));
		assert_eq!(title(&format!("{fits} c")), Some(format!("{fits}…")));
		assert_eq!(title(&format!("{fits}b")), Some("a".repeat(29) + " " + &"b".repeat(30) + "…"));

		assert_eq!(
			title("Make the list of sessions keep its place when a session above it changes its state").as_deref(),
			Some("Make the list of sessions keep its place when a session…")
		);
	}

	#[test]
	fn a_word_that_takes_most_of_the_title_is_cut() {
		assert_eq!(title(&"a".repeat(60)), Some("a".repeat(60)));
		assert_eq!(title(&"a".repeat(61)), Some("a".repeat(60) + "…"));
		assert_eq!(title(&"修".repeat(500)), Some("修".repeat(60) + "…"));
		assert_eq!(title(&("Fix ".to_owned() + &"修".repeat(500))), Some("Fix ".to_owned() + &"修".repeat(56) + "…"));
	}

	#[test]
	fn a_title_comes_from_the_first_block_that_says_something() {
		let prompt = ["\n", "```\ncode", "Fix the list"].map(|text| return ContentBlock::Text(TextContent::new(text)));

		assert_eq!(title_of_prompt(&prompt).as_deref(), Some("Fix the list"));
	}
}
