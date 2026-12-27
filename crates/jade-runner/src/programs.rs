//! The module `jade:host/programs`, which passes the calls of the plugin on to
//! the `programs` interface of the host.

use crate::component::bindings::jade::host::programs;
use crate::component::bindings::jade::host::programs::Limits;
use crate::component::bindings::jade::host::programs::Output;
use crate::values::FromPlugin;
use rquickjs::Ctx;
use rquickjs::Exception;
use rquickjs::Function;
use rquickjs::Module;
use rquickjs::Object;
use rquickjs::Value;
use rquickjs::function::Constructor;
use rquickjs::function::Opt;
use rquickjs::module::Declarations;
use rquickjs::module::Exports;
use rquickjs::module::ModuleDef;

const NAME: &str = "jade:host/programs";

struct Programs;

impl ModuleDef for Programs {
	fn declare(declarations: &Declarations<'_>) -> rquickjs::Result<()> {
		declarations.declare("find")?.declare("run")?;

		return Ok(());
	}

	fn evaluate<'js>(context: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
		exports
			.export("find", define_find(context)?)?
			.export("run", define_run(context)?)?;

		return Ok(());
	}
}

/// Declares the module, so that the plugin can import it.
pub fn declare(context: &Ctx<'_>) -> rquickjs::Result<()> {
	Module::declare_def::<Programs, _>(context.clone(), NAME)?;

	return Ok(());
}

fn define_find<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let find = |context: Ctx<'js>, name: Opt<Value<'js>>| -> rquickjs::Result<Option<String>> {
		let name: String = argument(&context, "find", "name", name)?;

		return Ok(programs::find(&name));
	};

	return Function::new(context.clone(), find)?.with_name("find");
}

fn define_run<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let run = |context: Ctx<'js>,
	           name: Opt<Value<'js>>,
	           arguments: Opt<Value<'js>>,
	           limits: Opt<Value<'js>>|
	 -> rquickjs::Result<Output> {
		let name: String = argument(&context, "run", "name", name)?;
		let arguments: Vec<String> = argument(&context, "run", "arguments", arguments)?;
		let limits: Limits = argument(&context, "run", "limits", limits)?;

		return programs::run(&name, &arguments, limits).map_err(|failure| return refuse(&context, &name, failure));
	};

	return Function::new(context.clone(), run)?.with_name("run");
}

/// Reads an argument, or throws a `TypeError` that names it.
pub fn argument<'js, Argument>(
	context: &Ctx<'js>,
	function: &str,
	name: &str,
	value: Opt<Value<'js>>,
) -> rquickjs::Result<Argument>
where
	Argument: FromPlugin,
{
	let value = value.0.unwrap_or_else(|| return Value::new_undefined(context.clone()));

	return Argument::from_plugin(&value).map_err(|mismatch| {
		return Exception::throw_type(context, &format!("{function}: {}", mismatch.inside(name)));
	});
}

/// Throws the failure of a run, as the error that the JavaScript tools of the
/// component model use: its `payload` is the failure.
fn refuse(context: &Ctx<'_>, name: &str, failure: programs::Failure) -> rquickjs::Error {
	let (payload, reason) = match failure {
		programs::Failure::NotDeclared => (
			"not-declared",
			"the plugin cannot run it: its manifest does not name the program or the interface \"programs\", or a function of the driver runs",
		),
		programs::Failure::NotFound => ("not-found", "it is not on the PATH of the host"),
		programs::Failure::TimedOut => ("timed-out", "it ran longer than its limit"),
		programs::Failure::OutputTooLarge => ("output-too-large", "it wrote more than its limit"),
	};

	return throw(context, name, reason, payload);
}

/// Throws the failure `payload` of a call about the program `name`.
pub fn throw(context: &Ctx<'_>, name: &str, reason: &str, payload: &str) -> rquickjs::Error {
	return error(context, &format!("{name}: {reason}"), payload)
		.map_or_else(|error| return error, |error| return context.throw(error.into_value()));
}

fn error<'js>(context: &Ctx<'js>, message: &str, payload: &str) -> rquickjs::Result<Object<'js>> {
	let constructor: Constructor = context.globals().get("Error")?;
	let error: Object = constructor.construct((message,))?;

	error.set("name", "ComponentError")?;
	error.set("payload", payload)?;

	return Ok(error);
}
