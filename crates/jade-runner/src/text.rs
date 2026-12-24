//! `TextEncoder` and `TextDecoder`, which the engine does not have.

use crate::values::FromPlugin;
use rquickjs::Ctx;
use rquickjs::Exception;
use rquickjs::Function;
use rquickjs::TypedArray;
use rquickjs::Value;
use rquickjs::convert::List;
use std::str;

/// The most bytes of a character that can come before its last one.
const INCOMPLETE_BYTES: usize = 3;

/// Defines the two global classes.
pub fn define(context: &Ctx<'_>) -> rquickjs::Result<()> {
	let define: Function = context.eval(include_str!("text.js"))?;

	return define.call((define_encode(context)?, define_decode(context)?));
}

fn define_encode<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let encode = |context: Ctx<'js>, text: rquickjs::String<'js>| {
		return TypedArray::<u8>::new(context, text.to_string_lossy()?.into_bytes());
	};

	return Function::new(context.clone(), encode)?.with_name("encode");
}

fn define_decode<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let decode = |context: Ctx<'js>, bytes: Value<'js>, fatal: bool, stream: bool| {
		let bytes = Vec::<u8>::from_plugin(&bytes)
			.map_err(|mismatch| return Exception::throw_type(&context, &mismatch.to_string()))?;

		return rquickjs::Result::Ok(decode(&bytes, fatal, stream).map(List));
	};

	return Function::new(context.clone(), decode)?.with_name("decode");
}

/// Decodes `bytes`, and returns the text and how many bytes at the end begin a
/// character that is not whole yet, when `stream` says that more bytes follow.
/// Nothing when `fatal` and the bytes are not valid.
fn decode(bytes: &[u8], fatal: bool, stream: bool) -> Option<(String, usize)> {
	let rest = stream.then(|| return incomplete(bytes));
	let rest = rest.unwrap_or_default();
	let whole = &bytes[..bytes.len() - rest];

	if fatal && str::from_utf8(whole).is_err() {
		return None;
	}

	return Some((String::from_utf8_lossy(whole).into_owned(), rest));
}

/// How many bytes at the end of `bytes` begin a character and do not end it.
fn incomplete(bytes: &[u8]) -> usize {
	return (1..=INCOMPLETE_BYTES.min(bytes.len()))
		.find(|length| {
			return str::from_utf8(&bytes[bytes.len() - length..])
				.is_err_and(|error| return error.valid_up_to() == 0 && error.error_len().is_none());
		})
		.unwrap_or(0);
}
