//! The values that cross between the host and the plugin, as the JavaScript
//! tools of the component model represent the types of WIT.

pub use self::mismatch::Mismatch;

use rquickjs::Array;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::TypedArray;
use rquickjs::Value;
use rquickjs::function::This;

mod agents;
mod background_programs;
mod changes;
mod driver;
mod mismatch;
mod programs;
mod settings;
mod worktrees;

/// How many bytes become a string at a time.
const CHUNK_BYTES: usize = 8 * 1024;

/// A value that the host reads from what a plugin gave.
pub trait FromPlugin: Sized {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch>;
}

impl FromPlugin for String {
	/// A string of JavaScript can hold half of a character, and one of WIT
	/// cannot, so such a half becomes U+FFFD.
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		return value
			.as_string()
			.and_then(|string| return string.to_string_lossy().ok())
			.ok_or_else(|| return Mismatch::new("a string", value));
	}
}

impl FromPlugin for u32 {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let mismatch = || return Mismatch::new("a whole number from 0 to 4294967295", value);

		if let Some(integer) = value.as_int() {
			return Self::try_from(integer).map_err(|_| return mismatch());
		}

		let number = value.as_float().ok_or_else(mismatch)?;

		if number.fract() != 0.0 || !(0.0..=f64::from(Self::MAX)).contains(&number) {
			return Err(mismatch());
		}

		// The check above keeps the whole value.
		#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
		return Ok(number as Self);
	}
}

impl<T> FromPlugin for Option<T>
where
	T: FromPlugin,
{
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		if value.is_undefined() || value.is_null() {
			return Ok(None);
		}

		return T::from_plugin(value).map(Some);
	}
}

impl<T> FromPlugin for Vec<T>
where
	T: FromPlugin,
{
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let array: &Array = value.as_array().ok_or_else(|| return Mismatch::new("an array", value))?;

		return (0..array.len())
			.map(|index| {
				let item: Value = array
					.get(index)
					.map_err(|_| return Mismatch::unreadable(array.ctx()).at(index))?;

				return T::from_plugin(&item).map_err(|mismatch| return mismatch.at(index));
			})
			.collect();
	}
}

impl FromPlugin for Vec<u8> {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let bytes = value
			.as_object()
			.and_then(|object| return object.as_typed_array::<u8>())
			.ok_or_else(|| return Mismatch::new("a Uint8Array", value))?;

		return read(bytes).map_err(|_| return Mismatch::unreadable(value.ctx()));
	}
}

/// Copies the bytes out of the engine. Reading its memory takes unsafe code, so
/// the engine makes strings with a character for each byte, which takes a small
/// part of the time of reading one byte after the other.
fn read(bytes: &TypedArray<'_, u8>) -> rquickjs::Result<Vec<u8>> {
	let length = bytes.len();
	let string: Object = bytes.ctx().globals().get("String")?;
	let from_characters: Function = string.get("fromCharCode")?;
	let apply: Function = from_characters.get("apply")?;
	let part: Function = bytes.get("subarray")?;
	let mut read = Vec::with_capacity(length);

	for start in (0..length).step_by(CHUNK_BYTES) {
		let chunk: Value = part.call((This(bytes.clone()), start, start + CHUNK_BYTES))?;
		let characters: String = apply.call((This(from_characters.clone()), (), chunk))?;

		read.extend(characters.chars().filter_map(|character| return u8::try_from(character).ok()));
	}

	return Ok(read);
}

/// The record that a plugin gave.
fn record<'a, 'js>(value: &'a Value<'js>) -> Result<&'a Object<'js>, Mismatch> {
	return value.as_object().ok_or_else(|| return Mismatch::new("an object", value));
}

/// A field of a record that a plugin gave.
fn field<T>(record: &Object<'_>, name: &str) -> Result<T, Mismatch>
where
	T: FromPlugin,
{
	let value: Value = record
		.get(name)
		.map_err(|_| return Mismatch::unreadable(record.ctx()).inside(name))?;

	return T::from_plugin(&value).map_err(|mismatch| return mismatch.inside(name));
}

/// The mismatch of a variant whose `tag` is none of the ones that `expected`
/// lists.
fn unknown_tag(variant: &Object<'_>, expected: &str) -> Mismatch {
	return variant.get::<_, Value>("tag").map_or_else(
		|_| return Mismatch::unreadable(variant.ctx()).inside("tag"),
		|tag| return Mismatch::new(expected, &tag).inside("tag"),
	);
}

/// A case of a variant that carries a value.
fn case<'js>(context: &Ctx<'js>, tag: &str, value: impl IntoJs<'js>) -> rquickjs::Result<Value<'js>> {
	let variant = Object::new(context.clone())?;

	variant.set("tag", tag)?;
	variant.set("val", value)?;

	return Ok(variant.into_value());
}

/// A case of a variant that carries nothing.
fn empty_case<'js>(context: &Ctx<'js>, tag: &str) -> rquickjs::Result<Value<'js>> {
	let variant = Object::new(context.clone())?;

	variant.set("tag", tag)?;

	return Ok(variant.into_value());
}
