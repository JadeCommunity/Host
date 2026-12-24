use jade_protocol::ContentBlock;
use jade_protocol::Session;

/// How many characters of a prompt a title keeps, before the ellipsis that
/// shows a cut.
const MAXIMUM_LENGTH: usize = 60;

/// The fewest characters that a fence of a Markdown code block has.
const MINIMUM_FENCE: usize = 3;

/// Whether `session` has no title to show.
pub(super) fn is_untitled(session: &Session) -> bool {
	return session.title.as_deref().is_none_or(is_blank);
}

/// Whether `title` shows nothing.
pub(super) fn is_blank(title: &str) -> bool {
	return title.trim().is_empty();
}

/// The title that a prompt gives its session (T-0153): its first line with a
/// letter or a digit, without the Markdown marks before it. A line of a code
/// block counts only when no line outside one does. A slash command is a line
/// like any other.
///
/// A longer line is cut at the end of a word. The cut falls inside a word that
/// takes more than half of the title, as in text without spaces.
pub(super) fn title_of_prompt(prompt: &[ContentBlock]) -> Option<String> {
	let mut code = None;

	for block in prompt {
		let ContentBlock::Text(text) = block else {
			continue;
		};

		let mut fence = None;

		for line in text.text.lines().map(str::trim) {
			if let Some(opening) = fence {
				if closes(line, opening) {
					fence = None;

					continue;
				}

				code = code.or_else(|| return says_something(line).then_some(line));

				continue;
			}

			fence = opening_fence(line);

			if fence.is_none() && says_something(line) {
				return Some(shorten(without_marks(line)));
			}
		}
	}

	return code.map(shorten);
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
	use super::title_of_prompt;
	use jade_protocol::ContentBlock;
	use jade_protocol::TextContent;

	fn title(prompt: &str) -> Option<String> {
		return title_of_prompt(&[ContentBlock::Text(TextContent::new(prompt))]);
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
