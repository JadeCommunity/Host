use super::FromPlugin;
use super::Mismatch;
use super::case;
use super::empty_case;
use super::field;
use super::record;
use crate::component::bindings::exports::jade::host::program_events::EndedProgram;
use crate::component::bindings::exports::jade::host::program_events::Outcome;
use crate::component::bindings::jade::host::background_programs::Limits;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

impl FromPlugin for () {
	/// A function of WIT without a result. What the plugin returns has no meaning.
	fn from_plugin(_value: &Value<'_>) -> Result<Self, Mismatch> {
		return Ok(());
	}
}

impl FromPlugin for Limits {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let limits = record(value)?;

		return Ok(Self {
			timeout_milliseconds: field(limits, "timeoutMilliseconds")?,
			output_bytes: field(limits, "outputBytes")?,
		});
	}
}

impl<'js> IntoJs<'js> for EndedProgram {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let ended = Object::new(context.clone())?;

		ended.set("program", self.program)?;
		ended.set("outcome", self.outcome)?;
		ended.set("outputBytes", self.output_bytes)?;
		ended.set("standardError", self.standard_error)?;

		return Ok(ended.into_value());
	}
}

impl<'js> IntoJs<'js> for Outcome {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		return match self {
			Self::Exited(code) => case(context, "exited", code),
			Self::Signaled => empty_case(context, "signaled"),
			Self::NotStarted => empty_case(context, "not-started"),
			Self::FolderRefused => empty_case(context, "folder-refused"),
			Self::TimedOut => empty_case(context, "timed-out"),
			Self::OutputTooLarge => empty_case(context, "output-too-large"),
		};
	}
}
