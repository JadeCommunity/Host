//! The desk: who starts the agent of a session, and what waits for it (T-0221).
//!
//! Whatever needs an agent becomes an errand of its session, and nobody asks before
//! whether one runs. [`Seat`] decides what follows, and this module carries it out
//! under the one lock of the desk, so that the agents get their orders in the order
//! of the decisions. Nothing under the lock waits for anything but the database.
//!
//! The task of an agent says what became of it with the number of its launch, and
//! says it once more when it ends, whatever ends it ([`Presence`]).
//!
//! The lock of the desk comes before that of a record. Nobody who holds a record
//! comes here.

use self::seat::Effect;
use self::seat::Event;
pub use self::seat::Launch;
use self::seat::Need;
use self::seat::Seat;
use super::prompt::CheckedPrompt;
use super::record::SentNow;
use super::record::SessionRecord;
use super::run::Ending;
use super::run::Order;
use super::sessions::Inner;
use super::sessions::Sessions;
use crate::session_store::RequestFailure;
use jade_protocol::AgentModel;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptContent;
use jade_protocol::QueueContinueError;
use jade_protocol::QueueSendNowError;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionSecret;
use jade_protocol::method::reason::AgentNotReady;
use jade_protocol::method::reason::ProjectFolderMissing;
use jade_protocol::method::reason::QueueFull;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

mod seat;

#[cfg(test)]
mod tests;

/// Why no agent came for an errand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refusal {
	/// The start failed, and the session shows why.
	NotOpen,

	FolderMissing(ProjectFolderMissing),
	AgentNotReady(AgentNotReady),
}

/// The way to an agent that has a process. The desk has the only one, so nothing is
/// sent to an agent that is gone.
pub(super) struct Line {
	pub orders: mpsc::UnboundedSender<Order>,

	/// The secret by which the agent asks the host something, when it can.
	pub secret: Option<SessionSecret>,

	/// The plugin that drives the session, and how often it had lost its instance
	/// when the driver had heard of the session.
	pub plugin: String,
	pub plugin_failures: u64,
}

impl Line {
	/// Starts a turn of `record` with `prompt`, or keeps it in the queue.
	///
	/// # Errors
	///
	/// Fails when the queue takes no more prompts.
	pub(super) fn prompt(
		&self,
		record: &SessionRecord,
		prompt: CheckedPrompt,
	) -> Result<SessionPromptResult, QueueFull> {
		let result = record.take_prompt(&prompt)?;

		self.give((!result.queued).then_some(prompt.blocks));

		return Ok(result);
	}

	/// Sends a prompt of the queue now, after cancelling the turn that runs.
	pub(super) fn send_now(
		&self,
		record: &SessionRecord,
		message: &MessageIdentifier,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<(), RequestFailure<QueueSendNowError>> {
		match record.send_now(message, models)? {
			SentNow::Started(blocks) => self.give(Some(blocks)),
			SentNow::After(Some(turn)) => self.send(Order::Interrupt(turn)),
			SentNow::After(None) => {}
		}

		return Ok(());
	}

	/// Lets the paused queue go on.
	pub(super) fn continue_queue(
		&self,
		record: &SessionRecord,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<(), RequestFailure<QueueContinueError>> {
		self.give(record.continue_queue(models)?);

		return Ok(());
	}

	/// Starts a turn with the reports that wait, when the session still rests.
	pub(super) fn take_reports(&self, record: &SessionRecord) {
		self.give(record.next_reports());
	}

	fn give(&self, blocks: Option<Vec<PromptContent>>) {
		if let Some(blocks) = blocks {
			self.send(Order::Give(blocks));
		}
	}

	pub(super) fn send(&self, order: Order) {
		// An agent whose task ended says so next, and that ends what it was to do.
		let _ = self.orders.send(order);
	}
}

type Work = Box<dyn FnOnce(Result<&Line, Refusal>) + Send>;

pub(super) enum Errand {
	/// Runs with the agent, or hears why there is none.
	WithAgent(Work),

	/// Ends the agent for `ending`, and runs once nothing is left of it.
	WithoutAgent { ending: Ending, done: oneshot::Sender<()> },
}

impl seat::Errand for Errand {
	fn need(&self) -> Need {
		return match self {
			Self::WithAgent(_) => Need::Agent,
			Self::WithoutAgent { .. } => Need::NoAgent,
		};
	}
}

/// Tells the desk what becomes of a launch. Whoever has it is the agent, from the
/// start on, and dropping it says that nothing is left.
pub(super) struct Presence {
	sessions: Weak<Inner>,
	session: SessionIdentifier,
	launch: Launch,

	/// What those hear who wait for an agent that never came.
	pub refusal: Refusal,
}

impl Presence {
	pub(super) const fn new(sessions: Weak<Inner>, session: SessionIdentifier, launch: Launch) -> Self {
		return Self { sessions, session, launch, refusal: Refusal::NotOpen };
	}

	/// Gives the desk the line to the process. Without it nobody knows the launch any
	/// more, and the process has to end.
	pub(super) fn connect(&self, line: Line) -> Result<(), Line> {
		let Some(inner) = self.sessions.upgrade() else {
			return Err(line);
		};

		return inner.desk.connect(&self.session, self.launch, line);
	}

	/// The agent has what it gets first, and does what waited for it.
	pub(super) fn is_up(&self) {
		self.tell(Event::Up(self.launch));
	}

	/// The agent ends. What comes from now on waits for the next one.
	pub(super) fn leaves(&self) {
		self.tell(Event::Leaves(self.launch));
	}

	/// The session needs its agent no longer. Returns whether it ends: `is_free` says
	/// whether every order was carried out, and none comes meanwhile.
	pub(super) fn rests(&self, is_free: impl FnOnce() -> bool) -> bool {
		return self.sessions.upgrade().is_some_and(|inner| {
			let sessions = Sessions { inner };

			return sessions.inner.desk.rests(&sessions, &self.session, self.launch, is_free);
		});
	}

	fn tell(&self, event: Event<Errand>) {
		if let Some(inner) = self.sessions.upgrade() {
			let sessions = Sessions { inner };

			sessions
				.inner
				.desk
				.hear(&sessions, &self.session, self.launch, event, &self.refusal);
		}
	}
}

impl Drop for Presence {
	fn drop(&mut self) {
		self.tell(Event::Gone(self.launch));
	}
}

/// What starts an agent. It returns at once, and the desk hears the rest later.
pub(super) trait Launcher {
	fn launch(&self, record: &Arc<SessionRecord>, launch: Launch);
}

struct Place {
	record: Arc<SessionRecord>,
	seat: Seat<Errand>,

	/// From when the process runs until nothing is left of it.
	line: Option<Arc<Line>>,
}

#[derive(Default)]
struct Places {
	by_session: HashMap<SessionIdentifier, Place>,

	/// How often each plugin lost its instance in a call of a session.
	plugin_failures: HashMap<String, (u64, Option<SessionError>)>,
}

#[derive(Default)]
pub(super) struct Desk {
	places: Mutex<Places>,

	/// The lines of the places once more, so that an order such as a cancel does not wait
	/// for a write of another session. Taken after `places`, and never over a write.
	lines: Mutex<HashMap<SessionIdentifier, Arc<Line>>>,
}

impl Desk {
	/// Gives the desk something to do with the agent of `record`.
	pub(super) fn ask(&self, launcher: &impl Launcher, record: &Arc<SessionRecord>, errand: Errand) {
		let mut places = self.lock();

		let place = places
			.by_session
			.entry(record.identifier().clone())
			.or_insert_with(|| return Place { record: Arc::clone(record), seat: Seat::default(), line: None });

		place.take(launcher, Event::Asked(errand), &Refusal::NotOpen);
		drop(places);
	}

	/// The process of the agent runs, and takes orders. Gives the line back when
	/// nobody knows the launch.
	fn connect(&self, session: &SessionIdentifier, launch: Launch, line: Line) -> Result<(), Line> {
		let mut places = self.lock();
		let lost = places.plugin_failures.get(&line.plugin).cloned();

		let Some(place) = places.place_of(session, launch) else {
			return Err(line);
		};

		// The plugin lost what it knew of the session while the process started.
		if let Some((failures, Some(error))) = lost
			&& failures > line.plugin_failures
		{
			line.send(Order::PluginFailed { error });
		}

		let line = Arc::new(line);

		self.lock_lines().insert(session.clone(), Arc::clone(&line));
		place.line = Some(line);
		drop(places);

		return Ok(());
	}

	/// The session needs its agent no longer. Returns whether it ends: `is_free` says
	/// whether every order was carried out, and none comes meanwhile.
	fn rests(
		&self,
		launcher: &impl Launcher,
		session: &SessionIdentifier,
		launch: Launch,
		is_free: impl FnOnce() -> bool,
	) -> bool {
		let mut places = self.lock();

		let Some(place) = places.place_of(session, launch).filter(|_| return is_free()) else {
			return false;
		};

		place.take(launcher, Event::Leaves(launch), &Refusal::NotOpen);
		drop(places);

		return true;
	}

	/// Sends `order` to the agent that runs the session. Gives it back when none does.
	pub(super) fn order(&self, session: &SessionIdentifier, order: Order) -> Result<(), Order> {
		return match self.lock_lines().get(session) {
			Some(line) => line.orders.send(order).map_err(|error| return error.0),
			None => Err(order),
		};
	}

	/// Forgets a session that is gone from the index. Returns whether it could: it
	/// cannot while an agent or an errand is there.
	pub(super) fn forget(&self, session: &SessionIdentifier) -> bool {
		let mut places = self.lock();
		let is_empty = places.by_session.get(session).is_none_or(|place| return place.seat.is_empty());

		if is_empty {
			places.by_session.remove(session);
		}

		drop(places);

		return is_empty;
	}

	/// The sessions whose agent has a process.
	pub(super) fn records(&self) -> Vec<Arc<SessionRecord>> {
		return self
			.lock()
			.by_session
			.values()
			.filter(|place| return place.line.is_some())
			.map(|place| return Arc::clone(&place.record))
			.collect();
	}

	/// The session whose agent has `secret`.
	pub(super) fn session_of(&self, secret: &SessionSecret) -> Option<SessionIdentifier> {
		return self
			.lock_lines()
			.iter()
			.find(|(_, line)| return line.secret.as_ref() == Some(secret))
			.map(|(session, _)| return session.clone());
	}

	/// What `look` finds at the line of the agent that runs the session.
	#[cfg(test)]
	pub(super) fn line_of<T>(&self, session: &SessionIdentifier, look: impl FnOnce(&Line) -> T) -> Option<T> {
		return self.lock_lines().get(session).map(|line| return look(line));
	}

	/// How often `plugin` lost its instance until now.
	pub(super) fn plugin_failures(&self, plugin: &str) -> u64 {
		return self
			.lock()
			.plugin_failures
			.get(plugin)
			.map_or(0, |(failures, _)| return *failures);
	}

	/// `plugin` lost its instance in a call of `failed`, and with it the state of every
	/// other session whose driver had started before. So their agents end, with `error`.
	pub(super) fn plugin_failed(&self, plugin: &str, failed: &SessionIdentifier, error: &SessionError) {
		let mut places = self.lock();
		let Places { by_session, plugin_failures } = &mut *places;
		let (failures, last) = plugin_failures.entry(plugin.to_owned()).or_default();

		*failures += 1;
		*last = Some(error.clone());

		by_session
			.iter()
			.filter(|(session, _)| return *session != failed)
			.filter_map(|(_, place)| return place.line.as_ref())
			.filter(|line| return line.plugin == plugin && line.plugin_failures < *failures)
			.for_each(|line| return line.send(Order::PluginFailed { error: error.clone() }));

		drop(places);
	}

	/// The agent of `launch` says `event`. Those who hear that none came hear
	/// `refusal`.
	fn hear(
		&self,
		launcher: &impl Launcher,
		session: &SessionIdentifier,
		launch: Launch,
		event: Event<Errand>,
		refusal: &Refusal,
	) {
		let mut places = self.lock();

		let Some(place) = places.place_of(session, launch) else {
			return;
		};

		if matches!(event, Event::Gone(_)) {
			self.lock_lines().remove(session);
			place.line = None;
		}

		place.take(launcher, event, refusal);
		drop(places);
	}

	fn lock_lines(&self) -> MutexGuard<'_, HashMap<SessionIdentifier, Arc<Line>>> {
		return self.lines.lock().unwrap_or_else(PoisonError::into_inner);
	}

	fn lock(&self) -> MutexGuard<'_, Places> {
		// An errand that panics leaves its session with an agent that knows nothing of it, which the person ends. The
		// others are untouched.
		return self.places.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

impl Places {
	/// The place of `session`, when `launch` is still its agent.
	fn place_of(&mut self, session: &SessionIdentifier, launch: Launch) -> Option<&mut Place> {
		return self
			.by_session
			.get_mut(session)
			.filter(|place| return place.seat.launch() == Some(launch));
	}
}

impl Place {
	fn take(&mut self, launcher: &impl Launcher, event: Event<Errand>, refusal: &Refusal) {
		for effect in self.seat.take(event) {
			match (effect, &self.line) {
				(Effect::Launch(launch), _) => launcher.launch(&self.record, launch),
				(Effect::Run(Errand::WithAgent(work)), Some(line)) => work(Ok(line)),
				(Effect::Run(Errand::WithAgent(work)) | Effect::Refuse(Errand::WithAgent(work)), _) => {
					work(Err(refusal.clone()));
				}
				(
					Effect::Run(Errand::WithoutAgent { done, .. }) | Effect::Refuse(Errand::WithoutAgent { done, .. }),
					_,
				) => {
					let _ = done.send(());
				}
				(Effect::End, line) => {
					if let (Some(line), Some(Errand::WithoutAgent { ending, .. })) = (line, self.seat.next()) {
						line.send(Order::End(*ending));
					}
				}
			}
		}
	}
}
