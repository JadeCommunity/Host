use super::desk::Presence;
use super::letter::Stopper;
use super::options::SessionOptions;
use super::output::Line;
use super::process::AgentProcess;
use super::process::OUTPUT_LINE_BYTES;
use super::record::SessionRecord;
use super::sessions::Inner;
use super::sessions::Sessions;
use crate::plugin::CallError;
use crate::plugin::DriverAction;
use crate::plugin::DriverCommand;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::session_store::Ask;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentModel;
use jade_protocol::Answerer;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::MessageIdentifier;
use jade_protocol::PermissionAnswerError;
use jade_protocol::PermissionAnswerParameters;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswerError;
use jade_protocol::QuestionAnswerParameters;
use jade_protocol::QueuePause;
use jade_protocol::SessionError;
use jade_protocol::SessionSetConfigurationOptionError;
use jade_protocol::StopReason;
use jade_protocol::TurnState;
use jade_protocol::method::reason::SessionNotOpen;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio::time::sleep_until;

/// How long the host keeps reading the output of an agent whose process
/// ended, for the lines it wrote last, before it ends what is left of the
/// group.
const OUTPUT_DRAIN: Duration = Duration::from_secs(1);

/// What the desk tells the task of an agent.
pub(super) enum Order {
	/// A turn started, with these blocks.
	Give(Vec<PromptContent>),

	/// Cancels the turn of this prompt, when it still runs, because one of the queue
	/// goes now.
	Interrupt(MessageIdentifier),

	/// Cancels the running turn, for `stopper`.
	Cancel { stopper: Stopper, reply: oneshot::Sender<()> },

	/// Changes a configuration option.
	Configure {
		option: ConfigurationOptionIdentifier,
		value: ConfigurationOptionValue,
		reply: oneshot::Sender<Result<(), SessionSetConfigurationOptionError>>,
	},

	/// Answers an ask of the agent, for the client `by`.
	Answer { answer: Box<Answer>, by: Answerer },

	/// Ends the agent, because somebody asked for it or the host stops.
	End(Ending),

	/// The person settled the session. Its agent leaves, unless a prompt came
	/// meanwhile.
	Settled,

	/// Ends the agent because its plugin lost the state of the session.
	PluginFailed { error: SessionError },
}

/// A person's answer to an ask of the agent, and where its result goes.
pub(super) enum Answer {
	Permission { parameters: PermissionAnswerParameters, reply: oneshot::Sender<Result<(), PermissionAnswerError>> },
	Question { parameters: QuestionAnswerParameters, reply: oneshot::Sender<Result<(), QuestionAnswerError>> },
}

/// Why the host ends the agent's process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
	/// The driver or a client asked for it.
	Requested,

	/// Something failed, and the session shows the error.
	Failed,

	/// The host stops.
	HostStopping,
}

/// How the agent's process ended.
#[derive(Debug, Clone, Copy)]
enum Exit {
	Status(ExitStatus),

	/// The host could not wait for the process, and killed its group.
	Unknown,
}

/// The task of a running agent: it owns the process, and handles one event at
/// a time.
pub(super) struct Run {
	record: Arc<SessionRecord>,
	agent: AgentIdentifier,
	plugins: Arc<PluginHost>,
	sessions: Weak<Inner>,
	options: SessionOptions,
	process: AgentProcess,
	orders: mpsc::UnboundedReceiver<Order>,

	/// The prompt that the driver got last. An end of a turn is about this one.
	given: Option<MessageIdentifier>,

	output_open: bool,
	exit: Option<Exit>,
	started: bool,
	plugin_usable: bool,
	ending: Option<Ending>,
	kill_at: Option<Instant>,
	drain_until: Option<Instant>,

	/// When the host ends the agent because its session rests.
	leaves_at: Option<Instant>,

	/// What the parent hears of a session that waits for the person.
	notice: WaitingNotice,

	// Declared last, so the desk hears that the agent is gone after its process is.
	presence: Presence,
}

/// When the parent of a started session hears that it waits for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitingNotice {
	/// The session does not wait, or a person started it.
	NotNeeded,

	/// At this time, when it still waits then.
	Due(Instant),

	/// The parent heard of it, and does so once.
	Told,
}

impl Run {
	pub(super) fn new(
		record: Arc<SessionRecord>,
		plugins: Arc<PluginHost>,
		sessions: Weak<Inner>,
		options: SessionOptions,
		process: AgentProcess,
		orders: mpsc::UnboundedReceiver<Order>,
		presence: Presence,
	) -> Self {
		return Self {
			agent: record.details().agent,
			record,
			plugins,
			sessions,
			options,
			process,
			orders,
			given: None,
			output_open: true,
			exit: None,
			started: false,
			plugin_usable: true,
			ending: None,
			kill_at: None,
			drain_until: None,
			leaves_at: None,
			notice: WaitingNotice::NotNeeded,
			presence,
		};
	}

	/// Carries out `actions`, which the driver returned when the session
	/// started, then handles the events of the agent until its process ends.
	///
	/// Between the two, the driver gets the value that the session showed last
	/// for each of its configuration options, so that the agent of a session
	/// that resumes runs with what the person picked (T-0067). What waited for the
	/// agent comes after them.
	pub(super) async fn run(mut self, actions: Vec<DriverAction>) {
		// Read before the start actions, which may emit the agent's defaults.
		let configuration = self.record.configuration_values();

		self.carry_out(actions);

		for (option, value) in configuration {
			if self.ending.is_some() {
				break;
			}

			self.command(&DriverCommand::ChangeConfiguration { option, value }).await;
		}

		if self.ending.is_none() {
			self.presence.is_up();
		}

		let start_deadline = Instant::now() + self.options.start_limit;

		while self.exit.is_none() || self.output_open {
			let prompt = self.next_prompt();

			self.tell_ended_turn();

			if let Some(prompt) = prompt {
				self.give(prompt).await;

				continue;
			}

			if self.ending.is_none() && self.record.releases_agent() {
				self.leave();
			}

			self.set_alarms();

			let leaves_at = self.leaves_at;

			let notice_at = match self.notice {
				WaitingNotice::Due(at) => Some(at),
				_ => None,
			};

			let kill_at = self.kill_at;
			let drain_until = self.drain_until;
			let accepting = !self.orders.is_closed();

			tokio::select! {
				biased;

				line = self.process.output.recv(), if self.output_open => self.on_line(line).await,
				status = self.process.child.wait(), if self.exit.is_none() => self.on_exit(status),
				order = self.orders.recv(), if accepting => self.on_order(order).await,
				() = sleep_until(start_deadline), if !self.started && self.ending.is_none() => self.on_start_limit(),
				() = sleep_until(kill_at.unwrap_or(start_deadline)), if kill_at.is_some() => {
					self.process.kill();
					self.kill_at = None;
				}
				() = sleep_until(leaves_at.unwrap_or(start_deadline)), if leaves_at.is_some() => self.leave(),
				() = sleep_until(notice_at.unwrap_or(start_deadline)), if notice_at.is_some() => {
					self.notice = WaitingNotice::Told;
					self.tell_waiting();
				}
				() = sleep_until(drain_until.unwrap_or(start_deadline)), if drain_until.is_some() => {
					// A process that the agent left behind holds the output open.
					self.process.kill();
					self.output_open = false;
				}
			}
		}

		self.finish().await;
	}

	/// The plugin that drives the session, unless it lost the state of it.
	fn plugin(&self) -> Option<&Plugin> {
		return self.plugins.plugin(self.record.plugin()).filter(|_| return self.plugin_usable);
	}

	async fn on_line(&mut self, line: Option<Line>) {
		let Some(line) = line else {
			self.output_open = false;

			return;
		};

		self.started = true;

		if self.ending == Some(Ending::Failed) {
			return;
		}

		let Some(plugin) = self.plugin() else {
			return;
		};

		// The long lines of an agent repeat what came before, such as every message of a run with its images. The
		// session goes on without them.
		if line.truncated {
			plugin.miss_output(self.record.identifier(), OUTPUT_LINE_BYTES);

			return;
		}

		let result = plugin.on_output(self.record.identifier(), &line.text).await;
		self.settle(result);
	}

	fn on_exit(&mut self, status: std::io::Result<ExitStatus>) {
		self.exit = Some(status.map_or_else(
			|_| {
				self.process.kill();

				return Exit::Unknown;
			},
			Exit::Status,
		));

		// What comes while its last lines are read waits for the next one.
		self.presence.leaves();

		if self.output_open {
			self.drain_until = Some(Instant::now() + OUTPUT_DRAIN);
		}
	}

	async fn on_order(&mut self, order: Option<Order>) {
		let Some(order) = order else {
			// The sessions of the host are gone, so nothing will ask for the
			// agent again.
			self.end(Ending::HostStopping);

			return;
		};

		// Whoever asks needs the agent, which rests from now on again.
		self.leaves_at = None;

		match order {
			Order::Give(blocks) => self.give(blocks).await,
			Order::Interrupt(turn) => {
				if self.record.running_prompt() == Some(turn) {
					self.cancel().await;
				}
			}
			Order::Cancel { stopper, reply } => {
				self.record.note_stop(stopper);
				self.record.forget_sent_now();
				self.cancel().await;

				let _ = reply.send(());
			}
			Order::Configure { option, value, reply } => {
				if self.ending.is_some() {
					let _ = reply.send(Err(self.not_open().into()));

					return;
				}

				if let Err(error) = self.record.check_configuration(&option, &value) {
					let _ = reply.send(Err(error));

					return;
				}

				self.record.hold_agent();

				self.command(&DriverCommand::ChangeConfiguration { option, value }).await;

				let _ = reply.send(Ok(()));
			}
			Order::Answer { answer, by } => self.answer(*answer, by).await,
			// The loop looks at the session after each order.
			Order::Settled => {}
			Order::End(ending) => {
				if ending == Ending::HostStopping {
					self.record.end_turn(Some(StopReason::HostStopped));
				}

				self.end(ending);
			}
			Order::PluginFailed { error } => {
				self.plugin_usable = false;
				self.end(Ending::Failed);
				self.record.set_error(Some(error));
			}
		}
	}

	/// Gives the driver the prompt of the turn that started, unless the agent ends.
	async fn give(&mut self, blocks: Vec<PromptContent>) {
		if self.ending.is_some() {
			return;
		}

		self.given = self.record.running_prompt();
		self.command(&DriverCommand::Prompt(blocks)).await;
	}

	/// Cancels the running turn, when one runs.
	async fn cancel(&mut self) {
		if self.ending.is_some() || self.record.turn() == TurnState::Idle {
			return;
		}

		// The asks are cancelled for every client before the agent hears of it, so no answer lands after a cancel.
		self.record.cancel_asks();
		self.command(&DriverCommand::Cancel).await;
	}

	/// Tells the other sessions when a turn of this one ended.
	fn tell_ended_turn(&self) {
		if self.record.take_ended_turn()
			&& let Some(inner) = self.sessions.upgrade()
		{
			Sessions { inner }.on_ended_turn(&self.record);
		}
	}

	/// Tells those above that this session has a turn.
	fn tell_above(&self) {
		if let Some(inner) = self.sessions.upgrade() {
			Sessions { inner }.tell_above(&self.record);
		}
	}

	/// Tells the parent that this session waits for the person.
	fn tell_waiting(&self) {
		if let Some(inner) = self.sessions.upgrade() {
			Sessions { inner }.on_long_wait(&self.record, self.options.waiting_notice);
		}
	}

	/// Sets when the host ends an agent that rests, and when the parent hears that
	/// the session waits for the person.
	fn set_alarms(&mut self) {
		let now = Instant::now();
		let may_leave = self.ending.is_none() && self.record.may_rest_without_agent();

		self.leaves_at = may_leave.then(|| return self.leaves_at.unwrap_or(now + self.options.rest_limit));

		self.notice = match (self.record.waits_for_person_in_started(), self.notice) {
			(false, _) => WaitingNotice::NotNeeded,
			(true, WaitingNotice::NotNeeded) => WaitingNotice::Due(now + self.options.waiting_notice),
			(true, notice) => notice,
		};
	}

	/// The prompt of the queue that follows the turn that ended. An agent that
	/// ends gets none, and the queue pauses.
	fn next_prompt(&self) -> Option<Vec<PromptContent>> {
		if self.ending.is_none() && self.exit.is_none() {
			return self.record.next_prompt(|| return self.models());
		}

		self.stop_queue();

		return None;
	}

	fn stop_queue(&self) {
		let pause = match self.ending {
			Some(Ending::HostStopping) => QueuePause::HostStopped,
			_ => QueuePause::TurnNotFinished,
		};

		self.record.stop_queue(pause);
	}

	/// The models in the list of the agent.
	fn models(&self) -> Vec<AgentModel> {
		return self
			.sessions
			.upgrade()
			.map_or_default(|sessions| return sessions.models(&self.agent));
	}

	fn not_open(&self) -> SessionNotOpen {
		return SessionNotOpen { session: self.record.identifier().clone() };
	}

	/// Takes a person's answer to an ask. The record accepts the first answer
	/// and publishes it, the client gets its reply, and then the driver gets
	/// the answer. The queue of the task orders the answers, so the driver
	/// gets only the first one.
	async fn answer(&mut self, answer: Answer, by: Answerer) {
		let command = match answer {
			Answer::Permission { parameters, reply } => {
				let result = self
					.record
					.answer(|requests| return requests.answer_permission(&parameters, by));

				let command =
					DriverCommand::AnswerPermission { request: parameters.request, option: parameters.option };

				reply_then(reply, result, command)
			}
			Answer::Question { parameters, reply } => {
				let result = self.record.answer(|requests| return requests.answer_question(&parameters, by));

				if result.is_ok() {
					self.record.hear_person();
				}

				let command =
					DriverCommand::AnswerQuestion { question: parameters.question, answer: parameters.answer };

				reply_then(reply, result, command)
			}
		};

		if let Some(command) = command {
			self.command(&command).await;
		}
	}

	fn on_start_limit(&mut self) {
		self.fail(format!(
			"the agent wrote nothing within the start limit of {}",
			describe_duration(self.options.start_limit)
		));
	}

	/// Gives the driver a command of a person, and carries out what it returns.
	async fn command(&mut self, command: &DriverCommand) {
		let Some(plugin) = self.plugin() else {
			return;
		};

		if let DriverCommand::ChangeConfiguration { option, value } = command {
			self.record.ask_configuration(option, value);
		}

		// A session that goes on with what it did not finish has no report any more.
		if matches!(command, DriverCommand::Prompt(_)) {
			self.tell_above();
		}

		let result = plugin.on_command(self.record.identifier(), command).await;
		self.settle(result);
	}

	fn settle(&mut self, result: Result<Vec<DriverAction>, CallError>) {
		match result {
			Ok(actions) => self.carry_out(actions),
			Err(error) => self.plugin_failed(&error),
		}
	}

	fn carry_out(&mut self, actions: Vec<DriverAction>) {
		for action in actions {
			match action {
				DriverAction::Emit(update) => self.record.apply_driver_update(*update),
				DriverAction::Write(bytes) => self.process.write(bytes),
				DriverAction::AskPermission(request) => self.record.ask(&Ask::Permission(*request)),
				DriverAction::AskQuestion(question) => self.record.ask(&Ask::Question(*question)),
				DriverAction::EndTurn(reason) => self.record.end_turn_of(self.given.as_ref(), reason),
				DriverAction::SignInRequired(hint) => self.sign_in_required(hint),
				DriverAction::Stop => self.end(Ending::Requested),
			}
		}
	}

	/// The agent needs the person to sign in (T-0013). The agent shows so in the
	/// list of agents, the turn that runs ends as refused, and the session
	/// shows the hint as its error. The agent has nothing more to say, so its
	/// process ends.
	fn sign_in_required(&mut self, hint: String) {
		if let Some(sessions) = self.sessions.upgrade() {
			sessions.sign_in_required(&self.record.details().agent, &hint);
		}

		self.record.end_turn(Some(StopReason::Refused));

		self.record.set_error(Some(SessionError::new(hint)));
		self.end(Ending::Requested);
	}

	/// A call into the plugin failed. When the plugin lost its instance, it
	/// lost the state of every session it drove, so they end too.
	fn plugin_failed(&mut self, error: &CallError) {
		let message = format!("the plugin {} failed: {error}", self.record.plugin());

		if error.discards_instance() {
			self.plugin_usable = false;

			if let Some(sessions) = self.sessions.upgrade() {
				sessions.end_plugin_sessions(self.record.plugin(), self.record.identifier(), &message);
			}
		}

		self.fail(message);
	}

	/// Ends the agent and shows `message` as the error of the session.
	fn fail(&mut self, message: String) {
		self.end(Ending::Failed);
		self.record.set_error(Some(SessionError::new(message)));
	}

	/// Ends the agent because the session needs it no longer. An order that waits
	/// goes first, because it can be a prompt.
	fn leave(&mut self) {
		if self.presence.rests(|| return self.orders.is_empty()) {
			self.end(Ending::Requested);
		}
	}

	/// Ends the agent's process: at once after a failure, and after the grace
	/// of the options otherwise. The first reason stays.
	fn end(&mut self, ending: Ending) {
		if self.ending.is_some() || self.exit.is_some() {
			self.ending.get_or_insert(ending);

			return;
		}

		self.ending = Some(ending);
		self.presence.leaves();

		if ending == Ending::Failed {
			self.process.kill();

			return;
		}

		self.process.terminate();
		self.kill_at = Some(Instant::now() + self.options.stop_grace);
	}

	/// The process ended and its output is read: tells the driver, ends the
	/// turn that still runs, and shows an error when the agent ended with one
	/// that nobody asked for.
	async fn finish(mut self) {
		let status = match self.exit {
			Some(Exit::Status(status)) => Some(status),
			_ => None,
		};

		if let Some(plugin) = self.plugin() {
			let result = plugin
				.on_exit(self.record.identifier(), status.and_then(|status| return status.code()))
				.await;

			match result {
				Ok(actions) => self.carry_out_after_exit(actions),
				Err(error) => self.plugin_failed(&error),
			}
		}

		let reason = match self.ending {
			Some(Ending::HostStopping) => StopReason::HostStopped,
			_ => StopReason::AgentExited,
		};

		self.record.end_turn(Some(reason));
		self.stop_queue();

		// An ask outside a turn waits too, and no agent is left to take its
		// answer.
		self.record.cancel_asks();
		self.record.forget_asked_model();

		let succeeded = status.is_some_and(|status| return status.success());

		if self.ending.is_none() && !succeeded {
			let standard_error = self.process.standard_error_lines(OUTPUT_DRAIN).await;

			self.record
				.set_error(Some(SessionError { message: describe_exit(status), standard_error }));
		}

		// The report of the turn has the error.
		self.tell_ended_turn();
	}

	/// Carries out what the driver returned for the end of the process. The
	/// process is gone, so writing to it and stopping it do nothing.
	fn carry_out_after_exit(&mut self, actions: Vec<DriverAction>) {
		let actions = actions
			.into_iter()
			.filter(|action| return !matches!(action, DriverAction::Write(_) | DriverAction::Stop))
			.collect();

		self.carry_out(actions);
	}
}

/// Sends `result` to the client that answered, and returns `command` for the
/// driver when the host accepted the answer.
fn reply_then<E>(
	reply: oneshot::Sender<Result<(), E>>,
	result: Result<(), E>,
	command: DriverCommand,
) -> Option<DriverCommand> {
	let accepted = result.is_ok();
	let _ = reply.send(result);

	return accepted.then_some(command);
}

fn describe_exit(status: Option<ExitStatus>) -> String {
	return match status.map(|status| return status.code()) {
		Some(Some(code)) => format!("the agent ended with the exit code {code}"),
		Some(None) => "a signal ended the agent".to_owned(),
		None => "the host could not wait for the agent, and ended it".to_owned(),
	};
}

/// Writes a duration for a person, in seconds.
fn describe_duration(duration: Duration) -> String {
	let seconds = duration.as_secs_f64();

	if (seconds - 1.0).abs() < f64::EPSILON {
		return "1 second".to_owned();
	}

	return format!("{seconds} seconds");
}
