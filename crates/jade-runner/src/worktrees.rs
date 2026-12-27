//! The module `jade:host/worktrees`, which passes the answers of the plugin about
//! repositories and their worktrees on to the host.

use crate::component::bindings::jade::host::worktrees;
use crate::programs::argument;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::Module;
use rquickjs::Value;
use rquickjs::function::Opt;
use rquickjs::module::Declarations;
use rquickjs::module::Exports;
use rquickjs::module::ModuleDef;

const NAME: &str = "jade:host/worktrees";

/// Passes a text for a question with this number on to the host.
type Answer = fn(u32, &str);

/// The functions of the module, with the name of their second argument.
const FUNCTIONS: [(&str, &str, Answer); 3] = [
	("answerList", "answer", worktrees::answer_list),
	("answerCheck", "answer", worktrees::answer_check),
	("fail", "problem", worktrees::fail),
];

struct Worktrees;

impl ModuleDef for Worktrees {
	fn declare(declarations: &Declarations<'_>) -> rquickjs::Result<()> {
		for (name, ..) in FUNCTIONS {
			declarations.declare(name)?;
		}

		return Ok(());
	}

	fn evaluate<'js>(context: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
		for (name, text, answer) in FUNCTIONS {
			exports.export(name, define(context, name, text, answer)?)?;
		}

		return Ok(());
	}
}

/// Declares the module, so that the plugin can import it.
pub fn declare(context: &Ctx<'_>) -> rquickjs::Result<()> {
	Module::declare_def::<Worktrees, _>(context.clone(), NAME)?;

	return Ok(());
}

/// The function `name` of the module, whose second argument is called `second`.
fn define<'js>(
	context: &Ctx<'js>,
	name: &'static str,
	second: &'static str,
	answer: Answer,
) -> rquickjs::Result<Function<'js>> {
	let function = move |context: Ctx<'js>, number: Opt<Value<'js>>, text: Opt<Value<'js>>| -> rquickjs::Result<()> {
		let number: u32 = argument(&context, name, "number", number)?;
		let text: String = argument(&context, name, second, text)?;

		answer(number, &text);

		return Ok(());
	};

	return Function::new(context.clone(), function)?.with_name(name);
}
