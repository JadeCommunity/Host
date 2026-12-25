//! Cuts the texts of a driver that are longer than what Jade carries, and counts
//! what they lose.

/// Shortens `text` to `room` bytes, adds what it loses to
/// `characters_left_out`, and returns the bytes that it takes.
pub(super) fn shorten_text(text: &mut String, characters_left_out: &mut Option<u64>, room: usize) -> usize {
	let end = text.floor_char_boundary(room);

	add_left_out(characters_left_out, cut(text, end));

	return end;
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
