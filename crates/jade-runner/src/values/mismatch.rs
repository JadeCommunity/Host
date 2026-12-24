use rquickjs::Ctx;
use rquickjs::Value;
use std::fmt;

/// How much of a string that does not fit a mismatch shows, in characters.
const SHOWN_CHARACTERS: usize = 40;

/// A value of a plugin that does not fit the type of the host API, and where
/// it is in what the plugin gave.
#[derive(Debug)]
pub struct Mismatch {
	/// The way to the value, from the inside out.
	path: Vec<String>,
	reason: String,
}

impl Mismatch {
	pub fn new(expected: &str, found: &Value<'_>) -> Self {
		return Self { path: Vec::new(), reason: format!("expected {expected}, found {}", describe(found)) };
	}

	/// The mismatch of a value whose getter threw.
	pub fn unreadable(context: &Ctx<'_>) -> Self {
		// The error must not reach the plugin's next call.
		context.catch();

		return Self { path: Vec::new(), reason: "reading it threw an error".to_owned() };
	}

	/// The same mismatch, seen from the record whose field `name` holds the
	/// value.
	pub fn inside(mut self, name: &str) -> Self {
		self.path.push(format!(".{name}"));

		return self;
	}

	/// The same mismatch, seen from the list that holds the value at `index`.
	pub fn at(mut self, index: usize) -> Self {
		self.path.push(format!("[{index}]"));

		return self;
	}
}

impl fmt::Display for Mismatch {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let path: String = self.path.iter().rev().map(String::as_str).collect();

		if path.is_empty() {
			return formatter.write_str(&self.reason);
		}

		return write!(formatter, "{}: {}", path.trim_start_matches('.'), self.reason);
	}
}

fn describe(value: &Value<'_>) -> String {
	let Some(text) = value.as_string().and_then(|string| return string.to_string_lossy().ok()) else {
		return value.type_name().to_owned();
	};

	let shown: String = text.chars().take(SHOWN_CHARACTERS).collect();

	return format!("the string {shown:?}");
}
