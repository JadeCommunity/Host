use super::bindings::runner::jade::runner::reports::Level;
use super::error::CallError;
use crate::state::RotatingLog;
use humantime::format_rfc3339_millis;
use std::io;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::SystemTime;

/// The name of the file, in the folder of the logs.
pub const PLUGIN_LOG_FILE_NAME: &str = "plugins.log";

/// How large the file gets before it rotates, in bytes, and how many older
/// ones the host keeps. A plugin decides how much it writes, so it cannot fill
/// the disk.
const FILE_BYTES: u64 = 4 * 1024 * 1024;
const OLDER_FILES: usize = 2;

/// The longest text of one entry, in bytes. A longer one keeps its beginning.
const ENTRY_BYTES: usize = 16 * 1024;

/// Where the author of a plugin reads what it logged and why its calls failed.
/// Clones write to the same file.
#[derive(Debug, Clone, Default)]
pub struct PluginLog {
	/// Nothing when the host keeps no log, as in tests.
	file: Option<Arc<Mutex<RotatingLog>>>,
}

impl PluginLog {
	/// Opens the file at `path`, which rotates by size.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be opened.
	pub fn open(path: &Path) -> io::Result<Self> {
		let file = RotatingLog::open(path, FILE_BYTES, OLDER_FILES)?;

		return Ok(Self { file: Some(Arc::new(Mutex::new(file))) });
	}

	/// The log for the entries of one plugin.
	pub(super) fn of_plugin(&self, identifier: &str) -> PluginLogger {
		return PluginLogger { log: self.clone(), plugin: identifier.to_owned() };
	}

	fn write(&self, plugin: &str, level: &str, text: &str) {
		let Some(file) = &self.file else {
			return;
		};

		let time = format_rfc3339_millis(SystemTime::now());
		let entry = format!("{time} {plugin} {level}: {}\n", shorten(text.trim_end(), ENTRY_BYTES));

		// A log that cannot be written must not stop the plugin.
		let _ = file.lock().unwrap_or_else(PoisonError::into_inner).write_all(entry.as_bytes());
	}
}

/// Writes the entries of one plugin.
#[derive(Debug, Clone)]
pub(super) struct PluginLogger {
	log: PluginLog,
	plugin: String,
}

impl PluginLogger {
	/// Writes what the code of the plugin logged.
	pub(super) fn line(&self, level: Level, text: &str) {
		let level = match level {
			Level::Debug => "debug",
			Level::Information => "information",
			Level::Warning => "warning",
			Level::Error => "error",
		};

		self.log.write(&self.plugin, level, text);
	}

	/// Writes why a call of `function` failed, with the stack when the plugin
	/// threw.
	pub(super) fn failure(&self, function: &str, error: &CallError) {
		let mut text = format!("{function} failed: {error}");

		if let Some(stack) = error.stack().filter(|stack| return !stack.is_empty()) {
			text.push('\n');
			text.push_str(stack);
		}

		self.log.write(&self.plugin, "error", &text);
	}
}

/// The beginning of `text`, up to `limit` bytes and a mark that says so, when
/// it is longer.
pub(super) fn shorten(text: &str, limit: usize) -> String {
	if text.len() <= limit {
		return text.to_owned();
	}

	return format!("{} [...]", &text[..text.floor_char_boundary(limit)]);
}
