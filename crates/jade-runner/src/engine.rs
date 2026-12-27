//! The engine with one plugin in it, and the loop that runs the plugin during a
//! call of the host.

use crate::background_programs;
use crate::changes;
use crate::component::bindings::jade::runner::reports::Failure;
use crate::console;
use crate::failure;
use crate::programs;
use crate::rejections::Rejections;
use crate::text;
use crate::timers::Timers;
use crate::values::FromPlugin;
use crate::worktrees;
use rquickjs::CatchResultExt;
use rquickjs::Context;
use rquickjs::Ctx;
use rquickjs::Module;
use rquickjs::Object;
use rquickjs::Persistent;
use rquickjs::Promise;
use rquickjs::Runtime;
use rquickjs::Value;
use rquickjs::function::Args;
use rquickjs::function::IntoArgs;
use std::collections::BTreeMap;
use std::fmt;
use std::mem;
use std::thread;

/// The name of the plugin's module, which the stack of an error shows.
const MODULE: &str = "server.js";

/// How much of the stack of the component JavaScript may use. Past it, the
/// plugin gets a `RangeError`. The build script gives the component more than
/// this, for the code of the runner around it.
const STACK_BYTES: usize = 256 * 1024;

/// The interfaces that a plugin exports, as the host asked for them.
type Interfaces = BTreeMap<Interface, Persistent<Object<'static>>>;

/// An interface that a plugin exports, as an object with functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Interface {
	Agents,
	Driver,
	ProgramEvents,
	ChangeEvents,
	WorktreeEvents,
}

impl Interface {
	/// The name of the export.
	const fn name(self) -> &'static str {
		return match self {
			Self::Agents => "agents",
			Self::Driver => "driver",
			Self::ProgramEvents => "programEvents",
			Self::ChangeEvents => "changeEvents",
			Self::WorktreeEvents => "worktreeEvents",
		};
	}
}

/// A function that the host calls in a plugin.
#[derive(Debug, Clone, Copy)]
pub struct Function {
	pub interface: Interface,
	pub name: &'static str,
}

impl fmt::Display for Function {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		return write!(formatter, "{}.{}", self.interface.name(), self.name);
	}
}

/// A plugin that loaded.
///
/// JavaScript runs only while the host is in a call. A call runs the plugin
/// until the answer of the called function is settled, and no longer: a timer
/// or a promise that is left waits, and goes on in the next call.
pub struct Engine {
	context: Context,
	timers: Timers,
	rejections: Rejections,
	interfaces: Interfaces,
}

impl Engine {
	/// Runs `source` as a module and keeps the interfaces it exports.
	///
	/// It fails when the module does not parse, when it throws, and when it does
	/// not export each of `functions`.
	pub fn load(source: &str, functions: &[Function]) -> Result<Self, Failure> {
		let runtime = Runtime::new().map_err(|error| return failure::of_runner(&error))?;
		runtime.set_max_stack_size(STACK_BYTES);

		let context = Context::full(&runtime).map_err(|error| return failure::of_runner(&error))?;
		let rejections = Rejections::track(&runtime);

		let mut engine = Self { context, timers: Timers::default(), rejections, interfaces: BTreeMap::new() };

		match engine.run(source, functions) {
			Ok(interfaces) => engine.interfaces = interfaces,
			Err(failure) => {
				// QuickJS aborts when it is freed while a timer still holds one of its values. The host drops this
				// instance and all its memory.
				mem::forget(engine);

				return Err(failure);
			}
		}

		return Ok(engine);
	}

	/// Calls `function` of the plugin, and runs the plugin until the answer is
	/// settled.
	///
	/// What came due since the last call runs first, so that the plugin sees
	/// things in the order in which they happened.
	pub fn call<Arguments, Answer>(&self, function: Function, arguments: Arguments) -> Result<Answer, Failure>
	where
		Arguments: for<'js> IntoArgs<'js>,
		Answer: FromPlugin,
	{
		return self.context.with(|context| {
			for timer in self.timers.due() {
				self.timers.run(&context, timer);
				run_microtasks(&context);
				self.rejections.report(&context, None);
			}

			let answer = self
				.begin(&context, function, arguments)
				.catch(&context)
				.map_err(|error| return failure::of_caught(&error))?;

			let value = self.settle(&context, &answer, function)?;

			return Answer::from_plugin(&value).map_err(|mismatch| {
				return failure::of_message(format!(
					"{function} returned a value that the host cannot take: {mismatch}"
				));
			});
		});
	}

	/// Runs `source`, and finds the interfaces of `functions` in what it exports.
	fn run(&self, source: &str, functions: &[Function]) -> Result<Interfaces, Failure> {
		return self.context.with(|context| {
			self.prepare(&context)
				.catch(&context)
				.map_err(|error| return failure::of_caught(&error))?;

			let (module, evaluated) = Module::declare(context.clone(), MODULE, source)
				.and_then(Module::eval)
				.catch(&context)
				.map_err(|error| return failure::of_caught(&error))?;

			self.settle(&context, &evaluated, MODULE)?;

			let exports = module
				.namespace()
				.catch(&context)
				.map_err(|error| return failure::of_caught(&error))?;

			let mut interfaces = Interfaces::new();

			for function in functions {
				let interface = exports
					.get::<_, Object>(function.interface.name())
					.ok()
					.filter(|interface| return interface.get::<_, rquickjs::Function>(function.name).is_ok())
					.ok_or_else(|| return missing(*function))?;

				interfaces
					.entry(function.interface)
					.or_insert_with(|| return Persistent::save(&context, interface));
			}

			return Ok(interfaces);
		});
	}

	/// Adds what a plugin finds in the engine besides the language.
	fn prepare(&self, context: &Ctx<'_>) -> rquickjs::Result<()> {
		console::define(context)?;
		text::define(context)?;
		self.timers.define(context)?;

		programs::declare(context)?;

		background_programs::declare(context)?;

		changes::declare(context)?;

		return worktrees::declare(context);
	}

	/// Calls `function`. The promise settles as what the function returned does,
	/// whether or not that is a promise.
	fn begin<'js>(
		&self,
		context: &Ctx<'js>,
		function: Function,
		arguments: impl IntoArgs<'js>,
	) -> rquickjs::Result<Promise<'js>> {
		// The host asks only for the interfaces that the plugin was loaded with.
		let interface = self
			.interfaces
			.get(&function.interface)
			.ok_or(rquickjs::Error::InvalidExport)?
			.clone()
			.restore(context)?;

		let mut call = Args::new(context.clone(), arguments.num_args());
		arguments.into_args(&mut call)?;
		call.this(interface.clone())?;

		let returned: Value = interface.get::<_, rquickjs::Function>(function.name)?.call_arg(call)?;
		let (promise, resolve, _) = context.promise()?;
		resolve.call::<_, ()>((returned,))?;

		return Ok(promise);
	}

	/// Runs the plugin until `answer` is settled, and waits for its timers.
	/// `name` names the answer in the failure of a promise that nothing can
	/// settle any more.
	fn settle<'js>(
		&self,
		context: &Ctx<'js>,
		answer: &Promise<'js>,
		name: impl fmt::Display,
	) -> Result<Value<'js>, Failure> {
		loop {
			run_microtasks(context);
			self.rejections.report(context, Some(answer));

			if let Some(result) = answer.result::<Value>() {
				return result.catch(context).map_err(|error| return failure::of_caught(&error));
			}

			let Some((timer, wait)) = self.timers.next() else {
				return Err(failure::of_message(format!(
					"{name} never answers: it waits for a promise, and no timer is left that could settle it"
				)));
			};

			if !wait.is_zero() {
				thread::sleep(wait);
			}

			self.timers.run(context, timer);
		}
	}
}

/// Runs the microtasks until none is left, and logs the errors that they threw.
fn run_microtasks(context: &Ctx<'_>) {
	while let Err(error) = context.drain_jobs() {
		if let Ok(value) = error.into_value(context) {
			console::uncaught(&value);
		}
	}
}

fn missing(function: Function) -> Failure {
	let interface = function.interface.name();

	return failure::of_message(format!(
		"{MODULE} must export \"{interface}\", an object with the function \"{}\"",
		function.name
	));
}
