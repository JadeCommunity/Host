use super::FromPlugin;
use super::Mismatch;
use super::field;
use super::record;
use crate::component::bindings::jade::host::programs::Limits;
use crate::component::bindings::jade::host::programs::Output;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

impl FromPlugin for Limits {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let limits = record(value)?;

		return Ok(Self {
			timeout_milliseconds: field(limits, "timeoutMilliseconds")?,
			output_bytes: field(limits, "outputBytes")?,
		});
	}
}

impl<'js> IntoJs<'js> for Output {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let output = Object::new(context.clone())?;

		output.set("exitCode", self.exit_code)?;
		output.set("standardOutput", self.standard_output)?;
		output.set("standardError", self.standard_error)?;

		return Ok(output.into_value());
	}
}
