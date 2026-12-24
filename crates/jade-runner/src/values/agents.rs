use super::FromPlugin;
use super::Mismatch;
use super::field;
use super::record;
use super::unknown_tag;
use crate::component::bindings::exports::jade::host::agents::SignIn;
use crate::component::bindings::exports::jade::host::agents::Status;
use crate::component::bindings::exports::jade::host::agents::Support;
use rquickjs::Value;

impl FromPlugin for Status {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let status = record(value)?;

		return Ok(Self {
			version: field(status, "version")?,
			sign_in: field(status, "signIn")?,
			support: field(status, "support")?,
		});
	}
}

impl FromPlugin for SignIn {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let variant = record(value)?;
		let tag: Option<String> = field(variant, "tag").ok();

		return match tag.as_deref() {
			Some("unknown") => Ok(Self::Unknown),
			Some("signed-in") => Ok(Self::SignedIn),
			Some("required") => Ok(Self::Required(field(variant, "val")?)),
			_ => Err(unknown_tag(variant, "\"unknown\", \"signed-in\" or \"required\"")),
		};
	}
}

impl FromPlugin for Support {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let variant = record(value)?;
		let tag: Option<String> = field(variant, "tag").ok();

		return match tag.as_deref() {
			Some("supported") => Ok(Self::Supported),
			Some("unsupported") => Ok(Self::Unsupported(field(variant, "val")?)),
			_ => Err(unknown_tag(variant, "\"supported\" or \"unsupported\"")),
		};
	}
}
