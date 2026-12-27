//! The module `jade:host/changes`, which passes the answers of the plugin about the
//! changes of a session on to the host.

use crate::component::bindings::jade::host::changes;
use crate::component::bindings::jade::host::changes::FileContent;
use crate::programs::argument;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::Module;
use rquickjs::Value;
use rquickjs::function::Opt;
use rquickjs::module::Declarations;
use rquickjs::module::Exports;
use rquickjs::module::ModuleDef;

const NAME: &str = "jade:host/changes";

struct Changes;

impl ModuleDef for Changes {
	fn declare(declarations: &Declarations<'_>) -> rquickjs::Result<()> {
		declarations.declare("answerLook")?.declare("answerFile")?.declare("fail")?;

		return Ok(());
	}

	fn evaluate<'js>(context: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
		exports
			.export("answerLook", define_answer_look(context)?)?
			.export("answerFile", define_answer_file(context)?)?
			.export("fail", define_fail(context)?)?;

		return Ok(());
	}
}

/// Declares the module, so that the plugin can import it.
pub fn declare(context: &Ctx<'_>) -> rquickjs::Result<()> {
	Module::declare_def::<Changes, _>(context.clone(), NAME)?;

	return Ok(());
}

fn define_answer_look<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let answer = |context: Ctx<'js>, look: Opt<Value<'js>>, answer: Opt<Value<'js>>| -> rquickjs::Result<()> {
		let look: u32 = argument(&context, "answerLook", "look", look)?;
		let answer: String = argument(&context, "answerLook", "answer", answer)?;

		changes::answer_look(look, &answer);

		return Ok(());
	};

	return Function::new(context.clone(), answer)?.with_name("answerLook");
}

fn define_answer_file<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let answer = |context: Ctx<'js>, request: Opt<Value<'js>>, content: Opt<Value<'js>>| -> rquickjs::Result<()> {
		let request: u32 = argument(&context, "answerFile", "request", request)?;
		let answer: FileContent = argument(&context, "answerFile", "content", content)?;

		changes::answer_file(request, answer);

		return Ok(());
	};

	return Function::new(context.clone(), answer)?.with_name("answerFile");
}

fn define_fail<'js>(context: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
	let fail = |context: Ctx<'js>, number: Opt<Value<'js>>, problem: Opt<Value<'js>>| -> rquickjs::Result<()> {
		let number: u32 = argument(&context, "fail", "number", number)?;
		let problem: String = argument(&context, "fail", "problem", problem)?;

		changes::fail(number, &problem);

		return Ok(());
	};

	return Function::new(context.clone(), fail)?.with_name("fail");
}
