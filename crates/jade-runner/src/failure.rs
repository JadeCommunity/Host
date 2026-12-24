//! What a failure of a plugin tells its author.

use crate::component::bindings::jade::runner::reports::Failure;
use crate::console;
use rquickjs::CaughtError;
use rquickjs::Exception;
use rquickjs::Object;
use rquickjs::Value;

/// How many causes of an error the stack shows.
const CAUSES: usize = 8;

/// A failure that only has a message.
pub const fn of_message(message: String) -> Failure {
	return Failure { message, stack: String::new() };
}

/// A failure of the runner itself, such as an engine that does not start.
pub fn of_runner(error: &rquickjs::Error) -> Failure {
	return of_message(format!("the runner failed: {error}"));
}

/// The failure of code that threw.
pub fn of_caught(error: &CaughtError<'_>) -> Failure {
	return match error {
		CaughtError::Error(error) => of_runner(error),
		CaughtError::Exception(exception) => of_value(exception.as_value()),
		CaughtError::Value(value) => of_value(value),
	};
}

/// The failure of a value that was thrown. An error gives its name, its
/// message, its stack and those of its causes. Another value gives its text.
pub fn of_value(value: &Value<'_>) -> Failure {
	let Some(error) = as_error(value) else {
		return of_message(console::display(value));
	};

	let mut stack = stack(&error);
	let mut cause = property(&error, "cause");

	for _ in 0..CAUSES {
		let Some(value) = cause.take() else {
			break;
		};

		if !stack.is_empty() {
			stack.push('\n');
		}

		stack.push_str("Caused by: ");

		let Some(error) = as_error(&value) else {
			stack.push_str(&console::display(&value));

			break;
		};

		stack.push_str(&headline(&error));

		let lines = self::stack(&error);

		if !lines.is_empty() {
			stack.push('\n');
			stack.push_str(&lines);
		}

		cause = property(&error, "cause");
	}

	return Failure { message: headline(&error), stack };
}

fn as_error<'js>(value: &Value<'js>) -> Option<Object<'js>> {
	return value
		.clone()
		.into_object()
		.and_then(Exception::from_object)
		.map(Exception::into_object);
}

/// The name of an error and its message, as `String(error)` gives them.
fn headline(error: &Object<'_>) -> String {
	let name = string(error, "name").unwrap_or_else(|| return "Error".to_owned());
	let message = string(error, "message").unwrap_or_default();

	if message.is_empty() {
		return name;
	}

	return format!("{name}: {message}");
}

/// The lines of the stack, without the blank ones.
fn stack(error: &Object<'_>) -> String {
	let stack = string(error, "stack").unwrap_or_default();

	let lines: Vec<&str> = stack
		.lines()
		.map(str::trim_end)
		.filter(|line| return !line.is_empty())
		.collect();

	return lines.join("\n");
}

fn string(error: &Object<'_>, name: &str) -> Option<String> {
	return property(error, name)?.as_string()?.to_string_lossy().ok();
}

/// A property that is set. A getter that throws gives nothing.
fn property<'js>(error: &Object<'js>, name: &str) -> Option<Value<'js>> {
	let Ok(value) = error.get::<_, Value>(name) else {
		error.ctx().catch();

		return None;
	};

	return (!value.is_undefined() && !value.is_null()).then_some(value);
}
