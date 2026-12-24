use super::case;
use crate::component::bindings::jade::host::settings::Setting;
use crate::component::bindings::jade::host::settings::Value as SettingValue;
use rquickjs::BigInt;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

impl<'js> IntoJs<'js> for Setting {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let setting = Object::new(context.clone())?;

		setting.set("key", self.key)?;
		setting.set("value", self.value)?;

		return Ok(setting.into_value());
	}
}

impl<'js> IntoJs<'js> for SettingValue {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		return match self {
			Self::Text(text) => case(context, "text", text),
			Self::Number(number) => case(context, "number", number),
			Self::Integer(integer) => case(context, "integer", BigInt::from_i64(context.clone(), integer)?),
			Self::Boolean(boolean) => case(context, "boolean", boolean),
		};
	}
}
