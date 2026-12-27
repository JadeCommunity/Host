use crate::plugin::find_allowed;
use jade_protocol::FileMention;
use jade_protocol::TextContent;
use jade_protocol::mention_text;
use jade_protocol::method::reason::MentionInvalid;
use jade_protocol::method::reason::MentionOutside;
use std::fs;
use std::path::Component;
use std::path::Path;

/// Checks the mentions of a text for a session whose agent runs in `folder` (T-0168).
///
/// A path that names nothing is taken, because the agent can have removed the file since
/// the person wrote its name.
///
/// # Errors
///
/// Fails with the first mention that does not stand in the text as it says, or whose path is
/// neither in `folder` nor in a worktree of a repository there.
pub fn check_mentions<E>(text: &TextContent, folder: &Path) -> Result<(), E>
where
	E: From<MentionInvalid> + From<MentionOutside>,
{
	if text.mentions.is_empty() {
		return Ok(());
	}

	let units: Vec<u16> = text.text.encode_utf16().collect();
	let mut end = 0;

	for mention in &text.mentions {
		if mention.start < end || !stands_in(mention, &units) {
			return Err(MentionInvalid { path: mention.path.clone() }.into());
		}

		if !is_allowed(Path::new(&mention.path), folder) {
			return Err(MentionOutside { path: mention.path.clone() }.into());
		}

		end = mention.end;
	}

	return Ok(());
}

/// Whether `text`, in UTF-16, has the mention where it says, and an agent finds its two ends
/// there too.
fn stands_in(mention: &FileMention, text: &[u16]) -> bool {
	let Some(written) = mention_text(&mention.path, &mention.kind) else {
		return false;
	};

	let is_written = text
		.get(mention.start..mention.end)
		.is_some_and(|found| return written.encode_utf16().eq(found.iter().copied()));

	let character = |position: usize| {
		return text.get(position).and_then(|unit| return char::from_u32(u32::from(*unit)));
	};

	let before = mention.start.checked_sub(1).and_then(character);
	let after = character(mention.end);

	return is_written
		&& before.is_none_or(char::is_whitespace)
		&& !after.is_some_and(|after| return after.is_alphanumeric() || "/_-".contains(after));
}

fn is_allowed(path: &Path, folder: &Path) -> bool {
	// The search gives none, and where one leads can change with a link.
	if path.components().any(|component| return component == Component::ParentDir) {
		return false;
	}

	let path = folder.join(path);

	// Of what is gone, the folder counts that is still there.
	return path
		.ancestors()
		.find_map(|path| return fs::canonicalize(path).ok())
		.and_then(|path| {
			if path.is_dir() {
				return Some(path);
			}

			return path.parent().map(Path::to_path_buf);
		})
		.is_some_and(|around| return find_allowed(&[folder.to_path_buf()], &around).is_some());
}
