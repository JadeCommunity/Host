use std::collections::VecDeque;

/// One start of an agent. What an older one still says is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launch(u64);

/// Whether an agent runs a session. Nothing else says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
	None,

	/// The checks, the plugin, the process, and what the agent gets first.
	Starting(Launch),

	/// It takes what is wanted of it.
	Up(Launch),

	/// It was told to end, or ends by itself. It gets nothing more.
	Leaving(Launch),
}

/// When an errand can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
	Agent,

	/// Once no agent is left, as for whoever closes the session.
	NoAgent,
}

/// Something that somebody wants of the agent of a session, or of its end.
pub trait Errand {
	fn need(&self) -> Need;
}

/// What happens to a seat.
#[derive(Debug)]
pub enum Event<E> {
	Asked(E),

	/// The agent started, and got what it gets first.
	Up(Launch),

	/// The agent ends for a reason of its own, or because the session needs it no
	/// longer.
	Leaves(Launch),

	/// Nothing is left of the agent, or it could not start. It is the last word of
	/// each launch, and always comes.
	Gone(Launch),
}

/// What follows, in this order.
#[derive(Debug)]
pub enum Effect<E> {
	/// Start an agent.
	Launch(Launch),

	/// The errand can run now.
	Run(E),

	/// No agent came, so the errand never runs.
	Refuse(E),

	/// Tell the agent to end, for the errand that waits for that.
	End,
}

/// The agent of one session, and what waits for it, in the order in which it came.
///
/// Every decision about an agent is here. Nothing waits, reads or writes, so a test
/// can try every order of the events.
#[derive(Debug, Clone)]
pub struct Seat<E> {
	agent: Agent,
	errands: VecDeque<E>,
	last_launch: u64,
}

impl<E> Default for Seat<E> {
	fn default() -> Self {
		return Self { agent: Agent::None, errands: VecDeque::new(), last_launch: 0 };
	}
}

impl<E> Seat<E>
where
	E: Errand,
{
	/// Whether no agent is there and nobody waits for one.
	pub fn is_empty(&self) -> bool {
		return self.agent == Agent::None && self.errands.is_empty();
	}

	/// The errand that is next.
	pub fn next(&self) -> Option<&E> {
		return self.errands.front();
	}

	/// The launch of the agent that is there in any way.
	pub const fn launch(&self) -> Option<Launch> {
		return match self.agent {
			Agent::None => None,
			Agent::Starting(launch) | Agent::Up(launch) | Agent::Leaving(launch) => Some(launch),
		};
	}

	/// Takes `event`, and says what follows from it.
	pub fn take(&mut self, event: Event<E>) -> Vec<Effect<E>> {
		let mut effects = Vec::new();

		match event {
			Event::Asked(errand) => self.errands.push_back(errand),
			Event::Up(launch) if self.agent == Agent::Starting(launch) => self.agent = Agent::Up(launch),
			Event::Leaves(launch) if self.launch() == Some(launch) => {
				self.refuse_after_start(launch, &mut effects);
				self.agent = Agent::Leaving(launch);
			}
			Event::Gone(launch) if self.launch() == Some(launch) => {
				self.refuse_after_start(launch, &mut effects);
				self.agent = Agent::None;
			}
			Event::Up(_) | Event::Leaves(_) | Event::Gone(_) => {}
		}

		self.go_on(&mut effects);

		return effects;
	}

	/// Does what the first errand allows, until it has to wait. An agent starts here
	/// and nowhere else, and only when there is none.
	fn go_on(&mut self, effects: &mut Vec<Effect<E>>) {
		while let Some(errand) = self.errands.front() {
			match (self.agent, errand.need()) {
				(Agent::Up(_), Need::Agent) | (Agent::None, Need::NoAgent) => {
					effects.extend(self.errands.pop_front().map(Effect::Run));
				}
				(Agent::None, Need::Agent) => {
					self.last_launch += 1;

					let launch = Launch(self.last_launch);
					self.agent = Agent::Starting(launch);
					effects.push(Effect::Launch(launch));
				}
				(Agent::Up(launch), Need::NoAgent) => {
					self.agent = Agent::Leaving(launch);
					effects.push(Effect::End);
				}
				(Agent::Starting(_) | Agent::Leaving(_), _) => return,
			}
		}
	}

	/// An agent that ends before it was up would end the next time too. So whoever
	/// waited for it hears it now, and no launch follows from this one.
	fn refuse_after_start(&mut self, launch: Launch, effects: &mut Vec<Effect<E>>) {
		if self.agent != Agent::Starting(launch) {
			return;
		}

		let (refused, others) = self
			.errands
			.drain(..)
			.partition::<VecDeque<E>, _>(|errand| return errand.need() == Need::Agent);

		self.errands = others;
		effects.extend(refused.into_iter().map(Effect::Refuse));
	}
}
