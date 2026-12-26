//! Every order of what can happen to the agent of a session (T-0221).
//!
//! `every_order` goes through all choices up to a depth, on the real desk, the real
//! record and SQLite. What the task of an agent does stands here as [`Agent`], because
//! a process and a plugin have a time of their own. After the last choice everything
//! goes on until nothing is left to do.

use super::Desk;
use super::Errand;
use super::Launch;
use super::Launcher;
use super::Line;
use super::Refusal;
use super::seat;
use super::seat::Effect;
use super::seat::Event;
use super::seat::Need;
use super::seat::Seat;
use crate::agent::prompt::CheckedPrompt;
use crate::agent::record::SessionPick;
use crate::agent::record::SessionRecord;
use crate::agent::record::Storage;
use crate::agent::run::Ending;
use crate::agent::run::Order;
use crate::configuration::SessionsConfiguration;
use crate::session_store::SessionIndex;
use crate::session_store::SessionStore;
use crate::session_store::tests::support::details;
use crate::settings::HostSettings;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptContent;
use jade_protocol::QueuePause;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::TranscriptEntry;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

/// What the person or the outside does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
	Prompt,
	SendNow,
	Continue,
	Configure,
	Close,
	Settle,

	/// The process of the agent runs, and the desk has its line.
	Connect,
	Fails,
	Up,

	/// The task takes the next order.
	Take,
	EndsTurn,

	/// The task looks at the queue after a turn that ended.
	Follows,

	/// The driver says once more that the turn before this one ended.
	EndsOldTurn,
	Rests,
	Exits,
	Gone,
}

/// What the person does, each once, and the prompt three times.
const OF_PERSON: [Act; 8] =
	[Act::Prompt, Act::Prompt, Act::Prompt, Act::SendNow, Act::Continue, Act::Configure, Act::Close, Act::Settle];

/// The task of an agent, as `Run` does it.
struct Agent {
	launch: Launch,
	orders: Option<mpsc::UnboundedReceiver<Order>>,
	is_up: bool,
	leaves: bool,
	given: Option<MessageIdentifier>,
	is_cancelled: bool,
}

#[derive(Default)]
struct Launches(RefCell<Vec<Launch>>);

impl Launcher for Launches {
	fn launch(&self, _: &Arc<SessionRecord>, launch: Launch) {
		self.0.borrow_mut().push(launch);
	}
}

struct Host {
	desk: Desk,
	launches: Launches,
	record: Arc<SessionRecord>,
	store: Arc<SessionStore>,
	agent: Option<Agent>,
	left: Vec<Act>,

	/// What the callers heard: a prompt that was taken, or nothing for the rest.
	heard: Arc<Mutex<Vec<Option<SessionPromptResult>>>>,
	asked: usize,
	closed: Vec<oneshot::Receiver<()>>,
	past: Vec<Act>,

	/// Every prompt that an agent got, over all agents.
	given: Vec<MessageIdentifier>,
}

impl Host {
	fn new(storage: &Storage, identifier: &str) -> Self {
		let details = details(identifier);

		let record = SessionRecord::create(
			details,
			"scripted".to_owned(),
			PathBuf::from("/tmp"),
			SessionPick::default(),
			storage,
		);

		return Self {
			desk: Desk::default(),
			launches: Launches::default(),
			record,
			store: Arc::clone(&storage.store),
			agent: None,
			left: OF_PERSON.to_vec(),
			heard: Arc::default(),
			asked: 0,
			closed: Vec::new(),
			past: Vec::new(),
			given: Vec::new(),
		};
	}

	/// What can happen now.
	fn choices(&self) -> Vec<Act> {
		let mut choices = self.left.clone();
		choices.dedup();

		let waits = !self.record.queued_prompts().is_empty();
		choices.retain(|act| return *act != Act::SendNow || waits);

		let Some(agent) = &self.agent else {
			return choices;
		};

		let Some(orders) = &agent.orders else {
			choices.extend([Act::Connect, Act::Fails]);

			return choices;
		};

		let runs = agent.given.is_some() && agent.given == self.record.running_prompt();

		for (act, is_possible) in [
			(Act::Up, !agent.is_up && !agent.leaves),
			(Act::Take, agent.is_up && !orders.is_empty()),
			(Act::EndsTurn, runs && !agent.leaves),
			(Act::Follows, self.record.goes_on() && !agent.leaves),
			(Act::EndsOldTurn, !runs && agent.is_up && agent.given.is_some()),
			(Act::Rests, agent.is_up && !agent.leaves && !self.record.goes_on() && self.record.releases_agent()),
			(Act::Exits, !agent.leaves),
			(Act::Gone, agent.leaves),
		] {
			choices.extend(is_possible.then_some(act));
		}

		return choices;
	}

	fn act(&mut self, act: Act) {
		self.past.push(act);

		if let Some(place) = self.left.iter().position(|left| return *left == act) {
			self.left.remove(place);
		}

		match act {
			Act::Prompt => {
				let text = vec![PromptContent::Text(TextContent::new("text"))];
				let prompt = CheckedPrompt::check(text, || unreachable!("it has no image")).expect("a prompt");
				let record = Arc::clone(&self.record);

				let Some(result) = record.queue_while_working(&prompt) else {
					self.ask(move |line| return Some(line.prompt(&record, prompt).expect("the queue has room")));
					self.take_launch();

					return self.check();
				};

				self.asked += 1;
				self.heard.lock().expect("no caller panics").push(result.ok());
			}
			Act::SendNow => {
				let message = self.record.queued_prompts().pop().expect("a prompt waits");
				let record = Arc::clone(&self.record);

				self.ask(move |line| {
					// The prompt can be gone from the queue when the agent comes.
					let _ = line.send_now(&record, &message, Vec::new);

					return None;
				});
			}
			Act::Continue => {
				let record = Arc::clone(&self.record);

				self.ask(move |line| {
					line.continue_queue(&record, Vec::new).expect("the prompts have no image");

					return None;
				});
			}
			Act::Configure => self.ask(|line| {
				line.send(Order::Settled);

				return None;
			}),
			Act::Close => {
				let (done, ended) = oneshot::channel();
				let errand = Errand::WithoutAgent { ending: Ending::Requested, done };

				self.desk.ask(&self.launches, &self.record, errand);
				self.closed.push(ended);
			}
			Act::Settle => self.record.settle(),
			_ => self.act_of_agent(act),
		}

		self.take_launch();
		self.check();
	}

	fn act_of_agent(&mut self, act: Act) {
		let session = self.record.identifier();
		let agent = self.agent.as_mut().expect("an agent");
		let launch = agent.launch;
		let hear = |event| self.desk.hear(&self.launches, session, launch, event, &Refusal::NotOpen);

		match act {
			Act::Connect => {
				let (orders, receiver) = mpsc::unbounded_channel();
				let line = Line { orders, secret: None, plugin: "scripted".to_owned(), plugin_failures: 0 };

				assert!(self.desk.connect(session, launch, line).is_ok(), "the desk knows the launch");
				agent.orders = Some(receiver);
			}
			Act::Up => {
				agent.is_up = true;
				hear(Event::Up(launch));
			}
			Act::Take => {
				let order = agent
					.orders
					.as_mut()
					.and_then(|orders| return orders.try_recv().ok())
					.expect("an order");

				match order {
					Order::Give(_) if !agent.leaves => {
						agent.given = self.record.running_prompt();
						self.given.extend(agent.given.clone());
					}
					Order::Interrupt(turn) => agent.is_cancelled |= self.record.running_prompt() == Some(turn),
					Order::End(_) => {
						agent.leaves = true;
						hear(Event::Leaves(launch));
					}
					_ => {}
				}
			}
			Act::EndsTurn => {
				let reason = if agent.is_cancelled { StopReason::Cancelled } else { StopReason::TurnEnded };

				agent.is_cancelled = false;
				self.record.end_turn_of(agent.given.as_ref(), Some(reason));
			}
			Act::Follows => {
				if self.record.next_prompt(Vec::new).is_some() {
					agent.given = self.record.running_prompt();
					self.given.extend(agent.given.clone());
				}
			}
			Act::EndsOldTurn => {
				let before = self.record.running_prompt();

				self.record.end_turn_of(agent.given.as_ref(), Some(StopReason::TurnEnded));
				assert_eq!(self.record.running_prompt(), before, "the turn of the next prompt goes on");
			}
			Act::Rests => {
				let is_free = agent.orders.as_ref().is_some_and(mpsc::UnboundedReceiver::is_empty);

				agent.leaves = self.desk.rests(&self.launches, session, launch, || return is_free);
				assert!(is_free || !agent.leaves, "an agent rests over an order");
			}
			Act::Exits => {
				agent.leaves = true;
				hear(Event::Leaves(launch));
			}
			Act::Gone | Act::Fails => {
				self.record.end_turn(Some(StopReason::AgentExited));
				self.record.stop_queue(QueuePause::TurnNotFinished);
				hear(Event::Gone(launch));

				// Only now, because the desk may start the next one before the task of this one ended.
				self.agent = None;
			}
			_ => unreachable!("{act:?} is of the person"),
		}
	}

	fn ask(&mut self, work: impl FnOnce(&Line) -> Option<SessionPromptResult> + Send + 'static) {
		let heard = Arc::clone(&self.heard);

		let errand = Errand::WithAgent(Box::new(move |line| {
			heard.lock().expect("no caller panics").push(line.ok().and_then(work));
		}));

		self.asked += 1;
		self.desk.ask(&self.launches, &self.record, errand);
	}

	fn take_launch(&mut self) {
		for launch in self.launches.0.take() {
			assert!(self.agent.is_none(), "a second agent starts beside the first");

			self.agent =
				Some(Agent { launch, orders: None, is_up: false, leaves: false, given: None, is_cancelled: false });
		}
	}

	/// What holds at every moment, in the memory and for a host that starts from the disk now.
	fn check(&self) {
		let mut given = self.given.clone();
		given.sort_by(|one, other| return one.0.cmp(&other.0));
		given.dedup();

		assert_eq!(given.len(), self.given.len(), "an agent got a prompt twice");

		let stored = self.store.cache(self.record.identifier()).expect("the session reads");
		let messages = stored.transcript.iter().filter_map(|entry| {
			return match entry {
				TranscriptEntry::Message(message) => Some(&message.identifier),
				_ => None,
			};
		});

		let on_disk: Vec<_> = messages
			.chain(stored.queue.iter().map(|prompt| return &prompt.message))
			.collect();

		for SessionPromptResult { message, .. } in self.heard.lock().expect("no caller panics").iter().flatten() {
			let count = on_disk.iter().filter(|stored| return **stored == message).count();

			assert_eq!(count, 1, "a prompt that was taken is on the disk once");
		}

		let transcript = &on_disk[..on_disk.len() - stored.queue.len()];

		assert!(self.given.iter().all(|given| return transcript.contains(&given)), "an agent knows more than the disk");
	}

	/// Lets everything go on, and checks that nobody waits for nothing.
	fn finish(&mut self) {
		const ORDER: [Act; 7] = [Act::Follows, Act::Take, Act::Gone, Act::Connect, Act::Up, Act::EndsTurn, Act::Rests];

		for _ in 0..60 {
			let choices = self.choices();
			let next = ORDER.iter().find(|act| return choices.contains(act));

			let Some(next) = next else {
				break;
			};

			self.act(*next);
		}

		assert_eq!(self.heard.lock().expect("no caller panics").len(), self.asked, "a caller never hears");
		assert!(self.closed.iter_mut().all(|closed| return closed.try_recv().is_ok()), "a caller never hears the end");
		assert_ne!(self.record.details().state, SessionState::Working, "a turn never ends");

		let queue = self.record.queued_prompts();

		assert!(queue.is_empty() || self.record.is_queue_paused(), "a prompt waits, and nobody says why");

		if self.record.is_settled() {
			assert!(self.agent.is_none(), "a settled session keeps its agent");
		}
	}
}

/// Says what came before a check that failed.
impl Drop for Host {
	fn drop(&mut self) {
		if thread::panicking() {
			println!("after {:?}", self.past);
		}
	}
}

fn storage() -> Storage {
	let store = Arc::new(SessionStore::open(Path::new(":memory:")).expect("the store opens"));
	let settings = HostSettings::new(&SessionsConfiguration::default(), &BTreeMap::new());

	return Storage { store, index: SessionIndex::new(Vec::new()), settings };
}

/// The person wrote, and the agent works on it.
const WORKS: [Act; 4] = [Act::Prompt, Act::Connect, Act::Up, Act::Take];

/// After `before`, goes through every choice of the first `depth` acts, and lets the rest happen.
/// Returns how many orders there are.
fn every_order(before: &[Act], depth: usize) -> usize {
	let mut storage = storage();
	let mut path: Vec<(usize, usize)> = Vec::with_capacity(depth);
	let mut orders = 0;

	loop {
		// The index looks through all its sessions, so each order has one of its own.
		storage.index = SessionIndex::new(Vec::new());

		let mut host = Host::new(&storage, &format!("session-{orders}"));

		for act in before {
			host.act(*act);
		}

		for place in 0..depth {
			let choices = host.choices();

			if choices.is_empty() {
				break;
			}

			if place == path.len() {
				path.push((0, choices.len()));
			}

			host.act(choices[path[place].0]);
		}

		host.finish();
		orders += 1;

		while path.pop_if(|(choice, count)| return *choice + 1 == *count).is_some() {}

		let Some((choice, _)) = path.last_mut() else {
			return orders;
		};

		*choice += 1;
	}
}

#[test]
fn no_order_of_the_events_starts_two_agents_or_leaves_a_caller_without_an_answer() {
	assert!(every_order(&[], 5) + every_order(&WORKS, 4) > 3000);
}

/// A minute and more. `cargo gc nextest run --run-ignored only every_long_order`
#[test]
#[ignore = "takes minutes"]
fn every_long_order() {
	for depth in 5..=7 {
		let started = std::time::Instant::now();

		let orders = every_order(&[], depth) + every_order(&WORKS, depth);

		println!("{depth}: {orders} in {:?}", started.elapsed());
	}
}

/// An errand with a number, for the seat alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Numbered(usize, Need);

impl seat::Errand for Numbered {
	fn need(&self) -> Need {
		return self.1;
	}
}

/// A seat, and what came of its errands.
#[derive(Clone, Default)]
struct Trial {
	seat: Seat<Numbered>,
	launches: Vec<Launch>,
	is_alive: bool,
	asked: usize,
	refused: usize,
	over: Vec<usize>,
}

impl Trial {
	fn take(&mut self, event: Event<Numbered>) {
		if matches!(event, Event::Gone(launch) if self.launches.last() == Some(&launch)) {
			self.is_alive = false;
		}

		for effect in self.seat.take(event) {
			match effect {
				Effect::Launch(launch) => {
					assert!(!self.is_alive, "a second agent starts beside the first");

					self.launches.push(launch);
					self.is_alive = true;
				}
				Effect::Run(errand) => self.over.push(errand.0),
				Effect::Refuse(errand) => {
					self.refused += 1;
					self.over.push(errand.0);
				}
				Effect::End => assert!(self.is_alive, "nobody is there to end"),
			}
		}
	}

	/// Every way on from here, also what a launch of before still says.
	fn try_all(&self, depth: usize) -> usize {
		self.clone().finish();

		if depth == 0 {
			return 1;
		}

		let old = self.launches.iter().rev().take(2);
		let signs = old.flat_map(|launch| return [Event::Up(*launch), Event::Leaves(*launch), Event::Gone(*launch)]);
		let asks = [Need::Agent, Need::NoAgent].map(|need| return Event::Asked(Numbered(self.asked, need)));

		return signs
			.chain(asks)
			.map(|event| {
				let mut next = self.clone();

				next.asked += usize::from(matches!(event, Event::Asked(_)));
				next.take(event);

				return next.try_all(depth - 1);
			})
			.sum();
	}

	/// Every agent dies before it is up. That ends all the same, and nobody waits.
	fn finish(mut self) {
		let before = self.launches.len();

		while let Some(launch) = self.seat.launch() {
			self.take(Event::Gone(launch));

			assert!(self.launches.len() <= before + 1, "a start that failed is tried again without end");
		}

		self.over.sort_unstable();

		assert_eq!(self.over, (0..self.asked).collect::<Vec<_>>(), "each errand is over once");
		assert!(self.seat.is_empty());
	}
}

#[test]
fn a_seat_ends_every_errand_once_in_every_order() {
	assert!(Trial::default().try_all(8) > 100_000);
}
