//! The module `jade:host/background-programs`, which passes the calls of the
//! plugin on to that interface of the host.

use crate::component::bindings::jade::host::background_programs;
use crate::component::bindings::jade::host::background_programs::Limits;
use crate::component::bindings::jade::host::background_programs::Refusal;
use crate::programs::argument;
use crate::programs::throw;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::Module;
use rquickjs::TypedArray;
use rquickjs::Value;
use rquickjs::function::Opt;
use rquickjs::module::Declarations;
use rquickjs::module::Exports;
use rquickjs::module::ModuleDef;

const NAME: &str = "jade:host/background-programs";

struct BackgroundPrograms;

impl ModuleDef for BackgroundPrograms {
	fn declare(declarations: &Declarations<'_>) -> rquickjs::Result<()> {
		declarations.declare("start")?.declare("read")?.declare("release")?;

		return Ok(());
	}

	fn evaluate<'js>(context: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
		exports
			.export("start", define_start(context)?)?
			.export("read", define_read(context)?)?
			.export("release", define_release(context)?)?;

		return Ok(());
	}
}

/// Declares the module, so that the plugin can import it.
pub fn declare(context: &Ctx<'_>) -> rquickjs::Result<()> {
	Module::declare_def::<BackgroundPrograms, _>(context.clone(), NAME)?;

	return Ok(());
}

fn define_start<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let start = |context: Ctx<'js>,
	             name: Opt<Value<'js>>,
	             arguments: Opt<Value<'js>>,
	             folder: Opt<Value<'js>>,
	             limits: Opt<Value<'js>>|
	 -> rquickjs::Result<u32> {
		let name: String = argument(&context, "start", "name", name)?;
		let arguments: Vec<String> = argument(&context, "start", "arguments", arguments)?;
		let folder: String = argument(&context, "start", "folder", folder)?;
		let limits: Limits = argument(&context, "start", "limits", limits)?;

		return background_programs::start(&name, &arguments, &folder, limits)
			.map_err(|refusal| return refuse(&context, &name, refusal));
	};

	return Function::new(context.clone(), start)?.with_name("start");
}

fn define_read<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let read = |context: Ctx<'js>,
	            program: Opt<Value<'js>>,
	            offset: Opt<Value<'js>>,
	            length: Opt<Value<'js>>|
	 -> rquickjs::Result<Option<TypedArray<'js, u8>>> {
		let program: u32 = argument(&context, "read", "program", program)?;
		let offset: u32 = argument(&context, "read", "offset", offset)?;
		let length: u32 = argument(&context, "read", "length", length)?;

		return background_programs::read(program, offset, length)
			.map(|bytes| return TypedArray::new(context, bytes))
			.transpose();
	};

	return Function::new(context.clone(), read)?.with_name("read");
}

fn define_release<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let release = |context: Ctx<'js>, program: Opt<Value<'js>>| -> rquickjs::Result<()> {
		background_programs::release(argument(&context, "release", "program", program)?);

		return Ok(());
	};

	return Function::new(context.clone(), release)?.with_name("release");
}

/// Throws why the host does not take a program, as a failure of `run` is thrown.
fn refuse(context: &Ctx<'_>, name: &str, refusal: Refusal) -> rquickjs::Error {
	let (payload, reason) = match refusal {
		Refusal::NotDeclared => (
			"not-declared",
			"the plugin cannot start it: its manifest does not name the program or the interface \"background-programs\", or a function of the driver runs",
		),
		Refusal::NotFound => ("not-found", "it is not on the PATH of the host"),
		Refusal::ArgumentRefused => ("argument-refused", "the host does not pass one of its arguments on"),
		Refusal::TooManyPrograms => (
			"too-many-programs",
			"the plugin has too many programs that did not end or whose output it did not release",
		),
	};

	return throw(context, name, reason, payload);
}
