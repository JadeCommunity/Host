//! The promises that were rejected while nothing handled them.

use crate::console;
use rquickjs::Ctx;
use rquickjs::Persistent;
use rquickjs::Promise;
use rquickjs::Runtime;
use rquickjs::Value;
use std::cell::RefCell;
use std::rc::Rc;

/// A rejected promise and its reason.
type Rejection = (Persistent<Value<'static>>, Persistent<Value<'static>>);

/// The rejections that nothing handles so far.
pub struct Rejections {
	open: Rc<RefCell<Vec<Rejection>>>,
}

impl Rejections {
	/// Follows the promises of `runtime`.
	pub fn track(runtime: &Runtime) -> Self {
		let open: Rc<RefCell<Vec<Rejection>>> = Rc::default();
		let tracked = Rc::clone(&open);

		runtime.set_host_promise_rejection_tracker(Some(Box::new(move |context, promise, reason, is_handled| {
			let promise = Persistent::save(&context, promise);

			// Something handled a promise after its rejection.
			if is_handled {
				tracked.borrow_mut().retain(|(rejected, _)| return *rejected != promise);

				return;
			}

			tracked.borrow_mut().push((promise, Persistent::save(&context, reason)));
		})));

		return Self { open };
	}

	/// Logs the reasons of the rejections that are still open, once each, but not
	/// that of `answer`, which the host gets. The caller has run the microtasks,
	/// so no handler is on its way any more.
	pub fn report<'js>(&self, context: &Ctx<'js>, answer: Option<&Promise<'js>>) {
		let answer = answer.map(|answer| return Persistent::save(context, answer.as_value().clone()));

		for (promise, reason) in self.open.take() {
			if answer.as_ref() == Some(&promise) {
				continue;
			}

			if let Ok(reason) = reason.restore(context) {
				console::uncaught(&reason);
			}
		}
	}
}
