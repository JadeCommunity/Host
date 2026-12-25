//! Enums that keep a value this version does not know (D-0071).
//!
//! Inside one protocol version the contract only grows, so a receiver meets
//! values that a later version added: a new stop reason, a new kind of update,
//! a new content block. Every enum of the session model decodes such a value
//! into a variant named `Unknown` that keeps it as it came, the way ACP v2
//! does, so the receiver neither fails nor loses it when it sends the value on.
//!
//! [`open_enum!`] makes an enum whose values are strings. [`open_union!`] makes
//! a tagged union: a JSON object whose tag member says which variant it is.

use schemars::Schema;
use serde::Deserializer;
use serde::Serializer;
use serde::de::DeserializeSeed;
use serde::de::Error as _;
use serde::de::IntoDeserializer as _;
use serde::de::MapAccess;
use serde::de::Visitor;
use serde::ser::SerializeMap as _;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use serde_json::map::IntoIter;
use std::fmt;
use std::marker::PhantomData;

/// A variant of a tagged union that this version does not know, kept as it
/// came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownVariant {
	/// The value of the union's tag, which no variant of this version has.
	pub tag: String,

	/// The other members of the object.
	pub fields: Map<String, Value>,
}

impl UnknownVariant {
	/// Writes the variant back as an object, with its tag under `tag_name`.
	///
	/// # Errors
	///
	/// Returns the error of the serializer.
	pub fn serialize_with_tag<S>(&self, tag_name: &str, serializer: S) -> Result<S::Ok, S::Error>
	where
		S: Serializer,
	{
		let mut map = serializer.serialize_map(Some(self.fields.len() + 1))?;
		map.serialize_entry(tag_name, &self.tag)?;

		for (name, value) in &self.fields {
			map.serialize_entry(name, value)?;
		}

		return map.end();
	}
}

/// A tagged union that [`open_union!`] makes.
pub trait TaggedUnion: Sized {
	/// Reads the variant with this tag from the other members of its object, or
	/// the variant `Unknown` for a tag that this version does not know.
	///
	/// A known tag whose object does not decode is an error. It does not become
	/// an unknown variant, so a sender that writes a known kind wrongly is
	/// caught.
	fn read<'de, A>(tag: String, members: A) -> Result<Self, A::Error>
	where
		A: MapAccess<'de>;
}

/// Reads a tagged union whose tag is the member `tag_name`.
///
/// The tag of what the host writes comes first, so the members after it go
/// straight into the variant. A transcript has several unions inside each
/// other, and reading each of them as a JSON value first took most of the time
/// of opening a long session (T-0173).
pub fn deserialize_union<'de, D, Union>(deserializer: D, tag_name: &'static str) -> Result<Union, D::Error>
where
	D: Deserializer<'de>,
	Union: TaggedUnion,
{
	return deserializer.deserialize_map(UnionVisitor { tag_name, union: PhantomData });
}

struct UnionVisitor<Union> {
	tag_name: &'static str,
	union: PhantomData<Union>,
}

impl<'de, Union> Visitor<'de> for UnionVisitor<Union>
where
	Union: TaggedUnion,
{
	type Value = Union;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return write!(formatter, "an object with the member {}", self.tag_name);
	}

	fn visit_map<A>(self, mut members: A) -> Result<Self::Value, A::Error>
	where
		A: MapAccess<'de>,
	{
		let mut earlier = Map::new();

		while let Some(name) = members.next_key::<String>()? {
			if name == self.tag_name {
				let tag = members.next_value()?;

				return Union::read(tag, Members { earlier: earlier.into_iter(), value: None, later: members });
			}

			earlier.insert(name, members.next_value()?);
		}

		return Err(A::Error::missing_field(self.tag_name));
	}
}

/// The members of an object without its tag: those that came before the tag,
/// and then the others, which are still to be read.
struct Members<A> {
	earlier: IntoIter,

	/// The value of the last name that `earlier` gave.
	value: Option<Value>,

	later: A,
}

impl<'de, A> MapAccess<'de> for Members<A>
where
	A: MapAccess<'de>,
{
	type Error = A::Error;

	fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
	where
		K: DeserializeSeed<'de>,
	{
		let Some((name, value)) = self.earlier.next() else {
			return self.later.next_key_seed(seed);
		};

		self.value = Some(value);

		return seed.deserialize(name.into_deserializer()).map(Some);
	}

	fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
	where
		V: DeserializeSeed<'de>,
	{
		return match self.value.take() {
			Some(value) => seed.deserialize(value).map_err(A::Error::custom),
			None => self.later.next_value_seed(seed),
		};
	}
}

/// Joins the lines of a documentation comment into the description of a
/// schema. A blank line separates two paragraphs.
pub fn documentation(lines: &[&str]) -> String {
	let mut text = String::new();

	for line in lines.iter().map(|line| line.trim()) {
		if line.is_empty() {
			if !text.is_empty() && !text.ends_with('\n') {
				text.push_str("\n\n");
			}

			continue;
		}

		if !text.is_empty() && !text.ends_with('\n') {
			text.push(' ');
		}

		text.push_str(line);
	}

	return text.trim().to_owned();
}

const UNKNOWN_DESCRIPTION: &str =
	"A value that a later version of the protocol adds. A receiver keeps it as it came and does not fail.";

/// The schema of an enum whose values are strings: one of the known values,
/// each with its description, or any other string.
pub fn string_enum_schema(description: &str, values: &[(&str, String)]) -> Schema {
	let mut choices: Vec<Value> = Vec::with_capacity(values.len() + 1);

	choices.extend(
		values
			.iter()
			.map(|(value, description)| json!({ "const": value, "description": description })),
	);

	let known: Vec<&str> = values.iter().map(|(value, _)| *value).collect();
	choices.push(json!({ "type": "string", "not": { "enum": known }, "description": UNKNOWN_DESCRIPTION }));

	return schemars::json_schema!({ "description": description, "anyOf": choices });
}

/// One variant of a tagged union, for [`union_schema`].
pub struct UnionVariant {
	pub tag: &'static str,
	pub description: String,
	pub schema: Schema,
}

/// The schema of a tagged union: an object with the tag of a known variant and
/// that variant's members, or an object with any other tag.
pub fn union_schema(description: &str, tag_name: &str, variants: Vec<UnionVariant>) -> Schema {
	let known: Vec<&str> = variants.iter().map(|variant| variant.tag).collect();
	let mut choices: Vec<Value> = Vec::with_capacity(variants.len() + 1);

	for variant in variants {
		let mut tag = Map::with_capacity(1);
		tag.insert(tag_name.to_owned(), json!({ "const": variant.tag }));

		choices.push(json!({
			"description": variant.description,
			"allOf": [variant.schema, { "type": "object", "properties": tag, "required": [tag_name] }],
		}));
	}

	let mut unknown_tag = Map::with_capacity(1);
	unknown_tag.insert(tag_name.to_owned(), json!({ "type": "string", "not": { "enum": known } }));

	choices.push(json!({
		"description": UNKNOWN_DESCRIPTION,
		"type": "object",
		"properties": unknown_tag,
		"required": [tag_name],
	}));

	return schemars::json_schema!({ "description": description, "oneOf": choices });
}

/// Defines an enum whose values travel as strings, with a variant `Unknown`
/// that keeps a value this version does not know.
///
/// ```text
/// open_enum! {
///     /// What the enum is.
///     pub enum Name {
///         /// What the variant means.
///         Variant = "variant",
///     }
/// }
/// ```
macro_rules! open_enum {
	(
		$(#[doc = $documentation:literal])*
		pub enum $name:ident {
			$(
				$(#[doc = $variant_documentation:literal])*
				$variant:ident = $value:literal,
			)+
		}
	) => {
		$(#[doc = $documentation])*
		#[derive(Debug, Clone, PartialEq, Eq, Hash)]
		pub enum $name {
			$(
				$(#[doc = $variant_documentation])*
				$variant,
			)+

			/// A value that this version of the protocol does not know, kept as
			/// it came. It never holds one of the known values.
			Unknown(String),
		}

		impl $name {
			/// The values that this version knows.
			pub const KNOWN: &'static [&'static str] = &[$($value),+];

			/// The value as it travels on the wire.
			#[must_use]
			pub fn as_str(&self) -> &str {
				return match self {
					$(Self::$variant => $value,)+
					Self::Unknown(value) => value,
				};
			}
		}

		impl From<String> for $name {
			fn from(value: String) -> Self {
				return match value.as_str() {
					$($value => Self::$variant,)+
					_ => Self::Unknown(value),
				};
			}
		}

		impl std::fmt::Display for $name {
			fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				return formatter.write_str(self.as_str());
			}
		}

		impl serde::Serialize for $name {
			fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
			where
				S: serde::Serializer,
			{
				return serializer.serialize_str(self.as_str());
			}
		}

		impl<'de> serde::Deserialize<'de> for $name {
			fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
			where
				D: serde::Deserializer<'de>,
			{
				return <String as serde::Deserialize>::deserialize(deserializer).map(Self::from);
			}
		}

		impl schemars::JsonSchema for $name {
			fn schema_name() -> std::borrow::Cow<'static, str> {
				return std::borrow::Cow::Borrowed(stringify!($name));
			}

			fn schema_id() -> std::borrow::Cow<'static, str> {
				return std::borrow::Cow::Borrowed(concat!(module_path!(), "::", stringify!($name)));
			}

			fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
				return $crate::open::string_enum_schema(
					&$crate::open::documentation(&[$($documentation),*]),
					&[$(($value, $crate::open::documentation(&[$($variant_documentation),*]))),+],
				);
			}
		}
	};
}

/// Defines a tagged union, with a variant `Unknown` that keeps an object whose
/// tag this version does not know. Each variant holds a struct, whose members
/// travel next to the tag.
///
/// ```text
/// open_union! {
///     /// What the union is.
///     #[derive(Eq)]
///     pub enum Name(tag = "type") {
///         /// What the variant means.
///         Variant(Members) = "variant",
///     }
/// }
/// ```
macro_rules! open_union {
	(
		$(#[doc = $documentation:literal])*
		$(#[derive($($derive:ident),+)])?
		pub enum $name:ident(tag = $tag:literal) {
			$(
				$(#[doc = $variant_documentation:literal])*
				$variant:ident($inner:ty) = $value:literal,
			)+
		}
	) => {
		$(#[doc = $documentation])*
		#[derive(Debug, Clone, PartialEq $($(, $derive)+)?)]
		pub enum $name {
			$(
				$(#[doc = $variant_documentation])*
				$variant($inner),
			)+

			/// A variant that this version of the protocol does not know, kept
			/// as it came.
			Unknown($crate::open::UnknownVariant),
		}

		impl $name {
			/// The tags that this version knows.
			pub const KNOWN: &'static [&'static str] = &[$($value),+];

			/// The tag of this variant.
			#[must_use]
			pub fn tag(&self) -> &str {
				return match self {
					$(Self::$variant(_) => $value,)+
					Self::Unknown(unknown) => &unknown.tag,
				};
			}
		}

		const _: () = {
			#[derive(serde::Serialize)]
			#[serde(tag = $tag)]
			enum Borrowed<'a> {
				$(
					#[serde(rename = $value)]
					$variant(&'a $inner),
				)+
			}

			impl serde::Serialize for $name {
				fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
				where
					S: serde::Serializer,
				{
					return match self {
						$(Self::$variant(inner) => serde::Serialize::serialize(&Borrowed::$variant(inner), serializer),)+
						Self::Unknown(unknown) => unknown.serialize_with_tag($tag, serializer),
					};
				}
			}

			impl $crate::open::TaggedUnion for $name {
				fn read<'de, A>(tag: String, members: A) -> Result<Self, A::Error>
				where
					A: serde::de::MapAccess<'de>,
				{
					let members = serde::de::value::MapAccessDeserializer::new(members);

					return match tag.as_str() {
						$($value => serde::Deserialize::deserialize(members).map(Self::$variant),)+
						_ => serde::Deserialize::deserialize(members)
							.map(|fields| return Self::Unknown($crate::open::UnknownVariant { tag, fields })),
					};
				}
			}

			impl<'de> serde::Deserialize<'de> for $name {
				fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
				where
					D: serde::Deserializer<'de>,
				{
					return $crate::open::deserialize_union(deserializer, $tag);
				}
			}
		};

		impl schemars::JsonSchema for $name {
			fn schema_name() -> std::borrow::Cow<'static, str> {
				return std::borrow::Cow::Borrowed(stringify!($name));
			}

			fn schema_id() -> std::borrow::Cow<'static, str> {
				return std::borrow::Cow::Borrowed(concat!(module_path!(), "::", stringify!($name)));
			}

			fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
				let variants = vec![
					$(
						$crate::open::UnionVariant {
							tag: $value,
							description: $crate::open::documentation(&[$($variant_documentation),*]),
							schema: generator.subschema_for::<$inner>(),
						},
					)+
				];

				return $crate::open::union_schema(
					&$crate::open::documentation(&[$($documentation),*]),
					$tag,
					variants,
				);
			}
		}
	};
}

pub(crate) use open_enum;
pub(crate) use open_union;
