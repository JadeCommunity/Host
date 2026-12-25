use super::identity::AgentIdentity;
use super::output::LineReader;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use tokio::io::AsyncRead;

/// How many lines of an agent's standard error the host keeps.
const KEPT_LINES: usize = 20;

/// The longest line that the host keeps, in bytes. A longer line keeps its
/// beginning.
const LINE_BYTES: usize = 2000;

/// The last lines that an agent wrote to its standard error, which the
/// session shows when the agent ends with an error. Clones share the lines.
#[derive(Debug, Clone, Default)]
pub(super) struct StandardErrorTail {
	lines: Arc<Mutex<VecDeque<String>>>,
}

impl StandardErrorTail {
	/// Reads `stream` to its end, and keeps its last lines, without the secret of
	/// `identity`.
	pub(super) async fn read(self, stream: impl AsyncRead + Unpin, identity: Option<AgentIdentity>) {
		let mut reader = LineReader::new(stream, LINE_BYTES);

		while let Some(mut line) = reader.next_line().await {
			if let Some(identity) = &identity {
				identity.hide_in(&mut line.text);
			}

			let mut lines = self.lock();

			if lines.len() == KEPT_LINES {
				lines.pop_front();
			}

			lines.push_back(line.text.trim_end_matches('\r').to_owned());
		}
	}

	/// The lines kept so far, oldest first.
	pub(super) fn lines(&self) -> Vec<String> {
		return self.lock().iter().cloned().collect();
	}

	fn lock(&self) -> MutexGuard<'_, VecDeque<String>> {
		// Every change under the lock is a single push or pop.
		return self.lines.lock().unwrap_or_else(PoisonError::into_inner);
	}
}
