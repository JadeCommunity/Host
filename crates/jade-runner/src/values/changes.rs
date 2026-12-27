use super::FromPlugin;
use super::Mismatch;
use super::field;
use super::record;
use super::unknown_tag;
use crate::component::bindings::exports::jade::host::change_events::FileRequest;
use crate::component::bindings::exports::jade::host::change_events::Look;
use crate::component::bindings::jade::host::changes::FileContent;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

impl FromPlugin for FileContent {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let variant = record(value)?;
		let tag: Option<String> = field(variant, "tag").ok();

		return match tag.as_deref() {
			Some("patch") => Ok(Self::Patch(field(variant, "val")?)),
			Some("binary") => Ok(Self::Binary),
			Some("too-large") => Ok(Self::TooLarge),
			Some("gone") => Ok(Self::Gone),
			_ => Err(unknown_tag(variant, "\"patch\", \"binary\", \"too-large\" or \"gone\"")),
		};
	}
}

impl<'js> IntoJs<'js> for Look {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let look = Object::new(context.clone())?;

		look.set("number", self.number)?;
		look.set("session", self.session)?;
		look.set("folder", self.folder)?;
		look.set("comparison", self.comparison)?;
		look.set("edited", self.edited)?;
		look.set("files", self.files)?;

		return Ok(look.into_value());
	}
}

impl<'js> IntoJs<'js> for FileRequest {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let request = Object::new(context.clone())?;

		request.set("number", self.number)?;
		request.set("session", self.session)?;
		request.set("comparison", self.comparison)?;
		request.set("repository", self.repository)?;
		request.set("path", self.path)?;
		request.set("oldPath", self.old_path)?;

		return Ok(request.into_value());
	}
}
