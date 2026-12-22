use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Runtime};
use std::cell::RefCell;
use std::time::Duration;

#[allow(unsafe_code)]
mod bindings {
	wit_bindgen::generate!({ path: "../wit", world: "runner" });
}

use bindings::jade::runner::host;

struct Engine { context: Context }

thread_local! { static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) }; }

struct Runner;

fn call_host(context: Ctx<'_>, name: String, payload: String) -> rquickjs::Result<String> {
	return host::call(&name, &payload).map_err(|error| return Exception::throw_message(&context, &error));
}

impl bindings::Guest for Runner {
	fn load(source: String) -> Result<(), String> {
		let runtime = Runtime::new().map_err(|error| return error.to_string())?;
		let context = Context::full(&runtime).map_err(|error| return error.to_string())?;
		context.with(|context| {
			let function = Function::new(context.clone(), call_host).catch(&context).map_err(|error| return error.to_string())?;
			context.globals().set("__callHost", function).catch(&context).map_err(|error| return error.to_string())?;
			context.eval::<(), _>(include_str!("prelude.js")).catch(&context).map_err(|error| return error.to_string())?;
			return context.eval::<(), _>(source).catch(&context).map_err(|error| return error.to_string());
		})?;
		ENGINE.with(|engine| *engine.borrow_mut() = Some(Engine { context }));
		return Ok(());
	}

	fn handle(name: String, payload: String) -> Result<String, String> {
		return ENGINE.with(|engine| {
			let engine = engine.borrow();
			let engine = engine.as_ref().ok_or("no plugin is loaded")?;
			engine.context.with(|context| {
				let start: Function = context.globals().get("__start").map_err(|error| return error.to_string())?;
				return start.call::<_, ()>((name, payload)).catch(&context).map_err(|error| return error.to_string());
			})?;
			loop {
				engine.context.with(|context| return context.drain_jobs().map_err(|_| return "a job failed".to_owned()))?;
				let (state, wait) = engine.context.with(|context| {
					let state: Function = context.globals().get("__state")?;
					let state: Option<Vec<String>> = state.call(())?;
					let wait: i64 = if state.is_some() { 0 } else { context.globals().get::<_, Function>("__timers")?.call(())? };
					return Ok::<_, rquickjs::Error>((state, wait));
				}).map_err(|error| return error.to_string())?;
				if let Some(state) = state {
					return if state[0] == "ok" { Ok(state[1].clone()) } else { Err(state[1].clone()) };
				}
				if wait < 0 { return Err("the plugin never answers".to_owned()); }
				std::thread::sleep(Duration::from_millis(wait.unsigned_abs()));
			}
		});
	}
}

#[allow(unsafe_code)]
mod export {
	use super::bindings;
	bindings::export!(Runner with_types_in bindings);
	use super::Runner;
}
