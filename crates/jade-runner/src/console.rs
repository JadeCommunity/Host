//! `console`, which writes to the log of the plugin.

use crate::component::bindings::jade::runner::reports;
use crate::component::bindings::jade::runner::reports::Failure;
use crate::component::bindings::jade::runner::reports::Level;
use crate::failure;
use rquickjs::Coerced;
use rquickjs::Ctx;
use rquickjs::Exception;
use rquickjs::FromJs;
use rquickjs::Function;
use rquickjs::Object;
use rquickjs::Value;
use rquickjs::function::Rest;

/// The functions that write a line, with the level of the line.
const FUNCTIONS: [(&str, Level); 8] = [
	("debug", Level::Debug),
	("trace", Level::Debug),
	("log", Level::Information),
	("info", Level::Information),
	("group", Level::Information),
	("groupCollapsed", Level::Information),
	("warn", Level::Warning),
	("error", Level::Error),
];

/// Defines the global `console`.
pub fn define(context: &Ctx<'_>) -> rquickjs::Result<()> {
	let console = Object::new(context.clone())?;

	for (name, level) in FUNCTIONS {
		let write = move |values: Rest<Value<'_>>| {
			let texts: Vec<String> = values.0.iter().map(display).collect();

			reports::log(level, &texts.join(" "));
		};

		console.set(name, Function::new(context.clone(), write)?.with_name(name)?)?;
	}

	console.set("groupEnd", Function::new(context.clone(), || {})?.with_name("groupEnd")?)?;

	return context.globals().set("console", console);
}

/// Logs a value that was thrown and that nothing in the plugin caught.
pub fn uncaught(value: &Value<'_>) {
	report(&failure::of_value(value));
}

/// Logs an error that nothing in the plugin caught.
pub fn report(failure: &Failure) {
	reports::log(Level::Error, &format!("Uncaught {}", text(failure)));
}

/// The text of a value: a string as it is, an error with its stack, and any
/// other value as JSON, or as JavaScript turns it into a string when it has no
/// JSON.
pub fn display(value: &Value<'_>) -> String {
	if let Some(string) = value.as_string() {
		return string.to_string_lossy().unwrap_or_default();
	}

	if let Some(exception) = value.clone().into_object().and_then(Exception::from_object) {
		return text(&failure::of_value(exception.as_value()));
	}

	if value.is_object()
		&& !value.is_function()
		&& let Some(json) = json(value)
	{
		return json;
	}

	return coerce(value);
}

fn text(failure: &Failure) -> String {
	if failure.stack.is_empty() {
		return failure.message.clone();
	}

	return format!("{}\n{}", failure.message, failure.stack);
}

/// The JSON of `value`, or nothing when it has none, as an object that holds
/// itself.
fn json(value: &Value<'_>) -> Option<String> {
	let context = value.ctx();

	let Ok(json) = context.json_stringify(value.clone()) else {
		// The error is of no use, and it must not reach the plugin.
		context.catch();

		return None;
	};

	return json?.to_string_lossy().ok();
}

/// What `String(value)` gives, or the type of a value that has no string.
fn coerce(value: &Value<'_>) -> String {
	let context = value.ctx();

	if let Some(description) = value.as_symbol().and_then(|symbol| return symbol.description().ok()) {
		return format!("Symbol({})", coerce(&description));
	}

	return Coerced::<String>::from_js(context, value.clone()).map_or_else(
		|_| {
			context.catch();

			return value.type_name().to_owned();
		},
		|text| return text.0,
	);
}
