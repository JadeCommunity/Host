use super::FromPlugin;
use super::Mismatch;
use super::case;
use super::empty_case;
use super::field;
use super::record;
use super::unknown_tag;
use crate::component::bindings::exports::jade::host::driver::Action;
use crate::component::bindings::exports::jade::host::driver::Command;
use crate::component::bindings::exports::jade::host::driver::ConfigurationChange;
use crate::component::bindings::exports::jade::host::driver::Launch;
use crate::component::bindings::exports::jade::host::driver::Listing;
use crate::component::bindings::exports::jade::host::driver::ListingAnswer;
use crate::component::bindings::exports::jade::host::driver::ModelChoice;
use crate::component::bindings::exports::jade::host::driver::PermissionAnswer;
use crate::component::bindings::exports::jade::host::driver::QuestionAnswer;
use crate::component::bindings::exports::jade::host::driver::SessionStart;
use crate::component::bindings::exports::jade::host::driver::Variable;
use rquickjs::Ctx;
use rquickjs::IntoJs;
use rquickjs::Object;
use rquickjs::Value;

/// The tags of an action, for the mismatch of another one.
const ACTIONS: &str =
	"\"emit\", \"write\", \"ask-permission\", \"ask-question\", \"end-turn\", \"sign-in-required\" or \"stop\"";

impl<'js> IntoJs<'js> for SessionStart {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let start = Object::new(context.clone())?;

		start.set("session", self.session)?;
		start.set("agent", self.agent)?;
		start.set("folder", self.folder)?;
		start.set("agentSession", self.agent_session)?;
		start.set("plan", self.plan)?;
		start.set("model", self.model)?;
		start.set("mode", self.mode)?;
		start.set("settings", self.settings)?;

		return Ok(start.into_value());
	}
}

impl<'js> IntoJs<'js> for ModelChoice {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let choice = Object::new(context.clone())?;

		choice.set("model", self.model)?;
		choice.set("effort", self.effort)?;

		return Ok(choice.into_value());
	}
}

impl<'js> IntoJs<'js> for Command {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		return match self {
			Self::Prompt(prompt) => case(context, "prompt", prompt),
			Self::Cancel => empty_case(context, "cancel"),
			Self::AnswerPermission(answer) => case(context, "answer-permission", answer),
			Self::AnswerQuestion(answer) => case(context, "answer-question", answer),
			Self::ChangeConfiguration(change) => case(context, "change-configuration", change),
		};
	}
}

impl<'js> IntoJs<'js> for PermissionAnswer {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let answer = Object::new(context.clone())?;

		answer.set("request", self.request)?;
		answer.set("option", self.option)?;

		return Ok(answer.into_value());
	}
}

impl<'js> IntoJs<'js> for QuestionAnswer {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let answer = Object::new(context.clone())?;

		answer.set("question", self.question)?;
		answer.set("answer", self.answer)?;

		return Ok(answer.into_value());
	}
}

impl<'js> IntoJs<'js> for ConfigurationChange {
	fn into_js(self, context: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
		let change = Object::new(context.clone())?;

		change.set("option", self.option)?;
		change.set("value", self.value)?;

		return Ok(change.into_value());
	}
}

impl FromPlugin for Launch {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let launch = record(value)?;

		return Ok(Self {
			arguments: field(launch, "arguments")?,
			environment: field(launch, "environment")?,
			actions: field(launch, "actions")?,
		});
	}
}

impl FromPlugin for Listing {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let listing = record(value)?;

		return Ok(Self {
			arguments: field(listing, "arguments")?,
			environment: field(listing, "environment")?,
			input: field(listing, "input")?,
		});
	}
}

impl FromPlugin for ListingAnswer {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		// A plugin for the host API 0.6 gives the offer alone.
		if value.is_string() {
			return String::from_plugin(value).map(Self::Offer);
		}

		let variant = record(value)?;
		let tag: Option<String> = field(variant, "tag").ok();

		return match tag.as_deref() {
			Some("write") => Ok(Self::Write(field(variant, "val")?)),
			Some("offer") => Ok(Self::Offer(field(variant, "val")?)),
			_ => Err(unknown_tag(variant, "\"write\" or \"offer\"")),
		};
	}
}

impl FromPlugin for Variable {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let variable = record(value)?;

		return Ok(Self { name: field(variable, "name")?, value: field(variable, "value")? });
	}
}

impl FromPlugin for Action {
	fn from_plugin(value: &Value<'_>) -> Result<Self, Mismatch> {
		let variant = record(value)?;
		let tag: Option<String> = field(variant, "tag").ok();

		return match tag.as_deref() {
			Some("emit") => Ok(Self::Emit(field(variant, "val")?)),
			Some("write") => Ok(Self::Write(field(variant, "val")?)),
			Some("ask-permission") => Ok(Self::AskPermission(field(variant, "val")?)),
			Some("ask-question") => Ok(Self::AskQuestion(field(variant, "val")?)),
			Some("end-turn") => Ok(Self::EndTurn(field(variant, "val")?)),
			Some("sign-in-required") => Ok(Self::SignInRequired(field(variant, "val")?)),
			Some("stop") => Ok(Self::Stop),
			_ => Err(unknown_tag(variant, ACTIONS)),
		};
	}
}
