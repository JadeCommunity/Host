//! Cuts the texts of a driver that are longer than what Jade carries, and counts
//! what they lose.

/// The most bytes of a command that a tool call keeps.
///
/// Linux gives a program no longer argument, so there a command that an agent
/// hands to `bash -c` is always whole. macOS takes up to 1 MiB. The transcript
/// holds each command for as long as the session exists, and every client gets it
/// with each snapshot.
pub(super) const MAXIMUM_COMMAND_LENGTH: usize = 128 * 1024;

/// The most bytes of the title of a request or of a question, and of its detail.
///
/// The title of a permission names the whole command (D-0156), so it holds the
/// longest one that a tool call keeps, with the words that a plugin puts before it.
pub(super) const MAXIMUM_ASKED_LENGTH: usize = MAXIMUM_COMMAND_LENGTH + 1024;

/// The most bytes of a text that names one thing among others, such as an answer.
/// It is more than a page of text.
pub(super) const MAXIMUM_NAME_LENGTH: usize = 4 * 1024;

const ELLIPSIS: char = '…';

/// Shortens `text` to `room` bytes, adds what it loses to
/// `characters_left_out`, and returns the bytes that it takes.
pub(super) fn shorten_text(text: &mut String, characters_left_out: &mut Option<u64>, room: usize) -> usize {
	let end = text.floor_char_boundary(room);

	add_left_out(characters_left_out, cut(text, end));

	return end;
}

/// Shortens words for the person to `room` bytes, with an ellipsis at their end,
/// and returns how many characters they lost.
///
/// A client that does not know the count still shows that something is missing.
pub(super) fn shorten_words(words: &mut String, room: usize) -> u64 {
	if words.len() <= room {
		return 0;
	}

	let end = words.floor_char_boundary(room - ELLIPSIS.len_utf8());
	let left_out = cut(words, end);

	words.push(ELLIPSIS);

	return left_out;
}

/// Shortens the title and the detail of a request or of a question, and adds what
/// they lose to `characters_left_out`.
pub(super) fn shorten_asked(title: &mut String, detail: Option<&mut String>, characters_left_out: &mut Option<u64>) {
	let from_title = shorten_words(title, MAXIMUM_ASKED_LENGTH);
	let from_detail = detail.map_or(0, |detail| return shorten_words(detail, MAXIMUM_ASKED_LENGTH));

	add_left_out(characters_left_out, from_title + from_detail);
}

/// Cuts `text` at `end`, and returns how many characters it lost.
pub(super) fn cut(text: &mut String, end: usize) -> u64 {
	let left_out = text[end..].chars().count();

	text.truncate(end);

	return left_out as u64;
}

/// Adds to what a plugin left out already.
pub(super) fn add_left_out(characters_left_out: &mut Option<u64>, more: u64) {
	if more > 0 {
		*characters_left_out = Some(characters_left_out.unwrap_or_default().saturating_add(more));
	}
}

#[cfg(test)]
mod tests {
	use super::shorten_words;

	#[test]
	fn words_that_fit_stay_whole_and_longer_ones_end_with_an_ellipsis() {
		let shortened = |words: &str| {
			let mut words = words.to_owned();
			let left_out = shorten_words(&mut words, 8);

			return (words, left_out);
		};

		assert_eq!(shortened(""), (String::new(), 0));
		assert_eq!(shortened("12345678"), ("12345678".to_owned(), 0));
		assert_eq!(shortened("123456789"), ("12345…".to_owned(), 4));
		assert_eq!(shortened("1234ééé"), ("1234…".to_owned(), 3), "a character is never cut in two");
	}
}
