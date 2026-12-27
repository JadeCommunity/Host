use crate::component::bindings::exports::jade::host::worktree_events::CheckRequest;
use crate::component::bindings::exports::jade::host::worktree_events::ListRequest;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

impl<'js> IntoJs<'js> for ListRequest {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let request = Object::new(context.clone())?;

		request.set("number", self.number)?;
		request.set("folder", self.folder)?;

		return Ok(request.into_value());
	}
}

impl<'js> IntoJs<'js> for CheckRequest {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let request = Object::new(context.clone())?;

		request.set("number", self.number)?;
		request.set("repository", self.repository)?;
		request.set("folder", self.folder)?;

		return Ok(request.into_value());
	}
}
