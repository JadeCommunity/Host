use jade_protocol::WORKTREE_OUTPUT_LIMIT;
use jade_protocol::WorktreeOutput;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;

/// How much the host reads at once.
const PIECE_BYTES: usize = 8 * 1024;

/// How many of the last lines a session shows with its error, and the most characters of
/// each.
const LAST_LINES: usize = 20;
const LINE_CHARACTERS: usize = 2000;

/// The end of what a command printed. It can be read while the command runs, and clones
/// share it.
#[derive(Debug, Clone, Default)]
pub struct Output {
	kept: Arc<Mutex<Kept>>,
}

#[derive(Debug, Default)]
struct Kept {
	bytes: Vec<u8>,
	truncated: bool,
}

impl Output {
	/// Reads `stream` to its end.
	pub async fn read(self, mut stream: impl AsyncRead + Unpin) {
		let mut piece = [0; PIECE_BYTES];

		// An error ends the output, as the end of the stream does.
		while let Ok(length @ 1..) = stream.read(&mut piece).await {
			self.add(&piece[..length]);
		}
	}

	pub fn add(&self, piece: &[u8]) {
		let mut kept = self.lock();
		kept.bytes.extend_from_slice(piece);

		let surplus = kept.bytes.len().saturating_sub(WORKTREE_OUTPUT_LIMIT);

		if surplus > 0 {
			kept.bytes.drain(..surplus);
			kept.truncated = true;
		}
	}

	/// What is there so far. After a cut it starts with a whole line, when it has one.
	pub fn text(&self) -> WorktreeOutput {
		let kept = self.lock();
		let truncated = kept.truncated;

		let start = kept
			.bytes
			.iter()
			.position(|byte| return *byte == b'\n')
			.filter(|position| return truncated && position + 1 < kept.bytes.len())
			.map_or(0, |position| return position + 1);

		let mut text = String::from_utf8_lossy(&kept.bytes[start..]).into_owned();
		drop(kept);

		// A byte that is replaced becomes three.
		if text.len() > WORKTREE_OUTPUT_LIMIT {
			text.drain(..text.ceil_char_boundary(text.len() - WORKTREE_OUTPUT_LIMIT));
		}

		return WorktreeOutput { text, truncated };
	}

	/// The last lines that say something, oldest first.
	pub fn last_lines(&self) -> Vec<String> {
		let WorktreeOutput { text, .. } = self.text();

		let lines: Vec<String> = text
			.lines()
			// A line that a program draws again and again ends as the person would see it.
			.map(|line| return line.trim_end().rsplit('\r').next().unwrap_or_default())
			.filter(|line| return !line.is_empty())
			.map(|line| return line.chars().take(LINE_CHARACTERS).collect())
			.collect();

		return lines[lines.len().saturating_sub(LAST_LINES)..].to_vec();
	}

	fn lock(&self) -> MutexGuard<'_, Kept> {
		// The bytes are whole after each change, so a panic leaves them usable.
		return self.kept.lock().unwrap_or_else(PoisonError::into_inner);
	}
}
