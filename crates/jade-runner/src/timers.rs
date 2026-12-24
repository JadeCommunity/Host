//! `setTimeout`, `setInterval` and the functions that clear them.

use crate::console;
use crate::failure;
use rquickjs::CatchResultExt;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::Persistent;
use rquickjs::Value;
use rquickjs::function::Opt;
use rquickjs::function::Rest;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use std::time::Instant;

/// The shortest time between two runs of an interval, so that one never keeps
/// the other timers from running.
const SHORTEST_INTERVAL: Duration = Duration::from_millis(1);

/// The longest delay of a timer, in milliseconds.
const LONGEST_DELAY: f64 = 2_147_483_647.0;

/// The timers of a plugin. Clones share them.
#[derive(Clone, Default)]
pub struct Timers {
	schedule: Rc<RefCell<Schedule>>,
}

#[derive(Default)]
struct Schedule {
	/// The timers, by when they are due and then by when they were set.
	queue: BTreeMap<(Instant, u32), Timer>,

	/// When each timer is due, to find it in the queue.
	due: HashMap<u32, Instant>,

	/// The identifier of the last timer that was set.
	last: u32,
}

#[derive(Clone)]
struct Timer {
	callback: Persistent<Function<'static>>,
	arguments: Vec<Persistent<Value<'static>>>,
	interval: Option<Duration>,
}

impl Schedule {
	fn insert(&mut self, identifier: u32, delay: Duration, timer: Timer) {
		let due = Instant::now() + delay;

		self.queue.insert((due, identifier), timer);
		self.due.insert(identifier, due);
	}

	fn remove(&mut self, identifier: u32) -> Option<Timer> {
		let due = self.due.remove(&identifier)?;

		return self.queue.remove(&(due, identifier));
	}
}

impl Timers {
	/// Defines the global functions.
	pub fn define(&self, context: &Ctx<'_>) -> rquickjs::Result<()> {
		let globals = context.globals();

		globals.set("setTimeout", self.setter(context, "setTimeout", false)?)?;
		globals.set("setInterval", self.setter(context, "setInterval", true)?)?;
		globals.set("clearTimeout", self.clearer(context, "clearTimeout")?)?;

		return globals.set("clearInterval", self.clearer(context, "clearInterval")?);
	}

	/// The timer that is due first, and how long until then.
	pub fn next(&self) -> Option<(u32, Duration)> {
		return self
			.schedule
			.borrow()
			.queue
			.first_key_value()
			.map(|((due, identifier), _)| return (*identifier, due.saturating_duration_since(Instant::now())));
	}

	/// The timers that are due now, in order.
	pub fn due(&self) -> Vec<u32> {
		let schedule = self.schedule.borrow();

		if schedule.queue.is_empty() {
			return Vec::new();
		}

		let now = Instant::now();

		return schedule
			.queue
			.keys()
			.take_while(|(due, _)| return *due <= now)
			.map(|(_, identifier)| return *identifier)
			.collect();
	}

	/// Runs a timer, unless something cleared it. An error of its callback goes
	/// to the log.
	pub fn run(&self, context: &Ctx<'_>, identifier: u32) {
		let Some(timer) = self.take(identifier) else {
			return;
		};

		if let Err(error) = call(context, timer).catch(context) {
			console::report(&failure::of_caught(&error));
		}
	}

	/// Takes a timer out of the queue to run it. An interval goes back in first,
	/// so that its callback can clear it.
	fn take(&self, identifier: u32) -> Option<Timer> {
		let mut schedule = self.schedule.borrow_mut();
		let timer = schedule.remove(identifier)?;

		if let Some(interval) = timer.interval {
			schedule.insert(identifier, interval, timer.clone());
		}

		return Some(timer);
	}

	fn setter<'js>(&self, context: &Ctx<'js>, name: &str, repeats: bool) -> rquickjs::Result<Function<'js>> {
		let timers = self.clone();

		let set = move |context: Ctx<'js>, callback: Function<'js>, delay: Opt<Value<'js>>, rest: Rest<Value<'js>>| {
			let delay = duration(delay.0.as_ref());

			let timer = Timer {
				callback: Persistent::save(&context, callback),
				arguments: rest
					.0
					.into_iter()
					.map(|argument| return Persistent::save(&context, argument))
					.collect(),
				interval: repeats.then(|| return delay.max(SHORTEST_INTERVAL)),
			};

			let mut schedule = timers.schedule.borrow_mut();
			schedule.last += 1;
			let identifier = schedule.last;
			schedule.insert(identifier, timer.interval.unwrap_or(delay), timer);

			return identifier;
		};

		return Function::new(context.clone(), set)?.with_name(name);
	}

	fn clearer<'js>(&self, context: &Ctx<'js>, name: &str) -> rquickjs::Result<Function<'js>> {
		let timers = self.clone();

		// A value that is not the identifier of a timer clears nothing, as in browsers.
		let clear = move |identifier: Opt<Value<'js>>| {
			let timer = identifier
				.0
				.and_then(|value| return value.as_int())
				.and_then(|value| return u32::try_from(value).ok())
				.and_then(|identifier| return timers.schedule.borrow_mut().remove(identifier));

			// Freeing a value can run code of the engine, so the schedule is not borrowed any more.
			drop(timer);
		};

		return Function::new(context.clone(), clear)?.with_name(name);
	}
}

fn call(context: &Ctx<'_>, timer: Timer) -> rquickjs::Result<()> {
	let arguments = timer
		.arguments
		.into_iter()
		.map(|argument| return argument.restore(context))
		.collect::<rquickjs::Result<Vec<_>>>()?;

	timer.callback.restore(context)?.call::<_, Value>((Rest(arguments),))?;

	return Ok(());
}

/// The delay that a plugin gave, which is nothing when it is no finite number.
fn duration(delay: Option<&Value<'_>>) -> Duration {
	let delay = delay
		.and_then(Value::as_number)
		.filter(|delay| return delay.is_finite())
		.unwrap_or_default();

	return Duration::from_secs_f64(delay.clamp(0.0, LONGEST_DELAY) / 1000.0);
}
