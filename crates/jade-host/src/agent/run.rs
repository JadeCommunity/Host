use super::effort;
use super::effort::EffortPick;
use super::effort::Reading;
use super::effort::Step;
use super::letter::Stopper;
use super::options::SessionOptions;
use super::output::Line;
use super::process::AgentProcess;
use super::process::OUTPUT_LINE_BYTES;
use super::prompt::CheckedPrompt;
use super::record::SessionRecord;
use super::sessions::Inner;
use super::sessions::Sessions;
use crate::event_log::Detail;
use crate::plugin::CallError;
use crate::plugin::DriverAction;
use crate::plugin::DriverCommand;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::session_store::Ask;
use crate::session_store::RequestFailure;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentModel;
use jade_protocol::Answerer;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionValue;
use jade_protocol::MessageIdentifier;
use jade_protocol::PermissionAnswerError;
use jade_protocol::PermissionAnswerParameters;
use jade_protocol::PromptContent;
use jade_protocol::QuestionAnswerError;
use jade_protocol::QuestionAnswerParameters;
use jade_protocol::QueueContinueError;
use jade_protocol::QueuePause;
use jade_protocol::QueueSendNowError;
use jade_protocol::SelectValue;
use jade_protocol::SessionError;
use jade_protocol::SessionPromptResult;
use jade_protocol::SessionSecret;
use jade_protocol::SessionSetConfigurationOptionError;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::TurnState;
use jade_protocol::Update;
use jade_protocol::method::reason::ConfigurationOptionValueInvalid;
use jade_protocol::method::reason::EffortNotSet;
use jade_protocol::method::reason::QueueFull;
use jade_protocol::method::reason::SessionNotOpen;
use std::collections::VecDeque;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio::time::sleep_until;

/// How long the host keeps reading the output of an agent whose process
/// ended, for the lines it wrote last, before it ends what is left of the
/// group.
const OUTPUT_DRAIN: Duration = Duration::from_secs(1);

/// What a method asks of the task of a running agent.
pub(super) enum Request {
	/// Sends a prompt, or keeps it in the queue while a turn runs.
	Prompt { prompt: CheckedPrompt, reply: oneshot::Sender<Result<SessionPromptResult, PromptNotTaken>> },

	/// Lets a paused queue go on.
	ContinueQueue { reply: oneshot::Sender<Result<(), RequestFailure<QueueContinueError>>> },

	/// Sends a prompt of the queue before the others, after cancelling the
	/// running turn.
	SendNow { message: MessageIdentifier, reply: oneshot::Sender<Result<(), RequestFailure<QueueSendNowError>>> },

	/// Gives the agent the reports that wait, when the session still rests. The
	/// sender drops when the agent ends and does not get them.
	TakeReports { reply: oneshot::Sender<()> },

	/// Cancels the running turn, for `stopper`.
	Cancel { stopper: Stopper, reply: oneshot::Sender<()> },

	/// Changes a configuration option, and with a model its effort.
	Configure {
		option: ConfigurationOptionIdentifier,
		value: ConfigurationOptionValue,
		effort: Option<String>,
		reply: oneshot::Sender<Result<(), SessionSetConfigurationOptionError>>,
	},

	/// Answers an ask of the agent, for the client `by`.
	Answer { answer: Box<Answer>, by: Answerer },

	/// Ends the agent, as `session/close` asks.
	Close,

	/// The person settled the session. Its agent leaves, unless a prompt came
	/// meanwhile.
	Settled,

	/// Ends the agent because the host stops (D-0042).
	HostStopping,

	/// Ends the agent because the person turned its plugin off (T-0246).
	PluginOff,

	/// Ends the agent because its plugin lost the state of the session.
	PluginFailed { error: SessionError },
}

impl Request {
	/// Whether a session that rests can start a turn for it.
	const fn can_start_turn(&self) -> bool {
		return matches!(
			self,
			Self::Prompt { .. } | Self::ContinueQueue { .. } | Self::SendNow { .. } | Self::TakeReports { .. }
		);
	}
}

/// Why the task of an agent did not take a prompt.
pub(super) enum PromptNotTaken {
	/// The agent ends.
	NotOpen,

	QueueFull(QueueFull),
}

/// A person's answer to an ask of the agent, and where its result goes.
pub(super) enum Answer {
	Permission { parameters: PermissionAnswerParameters, reply: oneshot::Sender<Result<(), PermissionAnswerError>> },
	Question { parameters: QuestionAnswerParameters, reply: oneshot::Sender<Result<(), QuestionAnswerError>> },
}

/// The side of a running agent that the methods hold. Clones talk to the same
/// task.
#[derive(Clone)]
pub(super) struct RunHandle {
	requests: mpsc::UnboundedSender<Request>,
	ended: watch::Receiver<bool>,

	/// Whether the agent leaves because the session needs it no longer. Held while
	/// a request is sent, while the task decides it and while the task ends, so the
	/// task refuses no request that was sent before and leaves none without an end.
	leaving: Arc<Mutex<bool>>,

	/// The secret by which the agent asks the host something, when it can.
	pub secret: Option<SessionSecret>,

	/// The plugin that drives the session.
	pub plugin: String,

	/// How many times the plugin had failed when the run started.
	pub plugin_failures: u64,
}

impl RunHandle {
	/// Whether the agent's task still runs.
	pub(super) fn is_running(&self) -> bool {
		return !*self.ended.borrow();
	}

	/// Whether the agent ends because the session needs it no longer. Another one
	/// can start for the session once this one ended.
	pub(super) fn is_leaving(&self) -> bool {
		return *lock(&self.leaving);
	}

	/// Sends `request` to the task. Gives it back when the task ended, and when
	/// the agent leaves.
	pub(super) fn send(&self, request: Request) -> Result<(), Request> {
		let leaving = lock(&self.leaving);

		if *leaving {
			return Err(request);
		}

		let sent = self.requests.send(request).map_err(|error| return error.0);
		drop(leaving);

		return sent;
	}

	/// Waits until the task ends.
	pub(super) async fn wait(&mut self) {
		// An error means the task is gone, which is what the caller waits for.
		let _ = self.ended.wait_for(|ended| return *ended).await;
	}
}

/// Why the host ends the agent's process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
	/// The driver or a client asked for it.
	Requested,

	/// Something failed, and the session shows the error.
	Failed,

	/// The host stops.
	HostStopping,

	/// The person turned the plugin off.
	PluginOff,
}

impl Ending {
	/// A word for the log of the host.
	const fn as_str(self) -> &'static str {
		return match self {
			Self::Requested => "requested",
			Self::Failed => "failed",
			Self::HostStopping => "host-stopping",
			Self::PluginOff => "plugin-off",
		};
	}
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
	requests: mpsc::UnboundedReceiver<Request>,
	ended: watch::Sender<bool>,
	leaving: Arc<Mutex<bool>>,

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

	/// The model and the effort that a person picked at once, until the agent runs
	/// with both. No turn starts meanwhile.
	effort: Option<EffortPick>,

	/// What came meanwhile and can start a turn, in its order.
	held: VecDeque<Request>,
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
		secret: Option<SessionSecret>,
		plugin_failures: u64,
	) -> (Self, RunHandle) {
		let (requests, receiver) = mpsc::unbounded_channel();
		let (ended, watcher) = watch::channel(false);
		let leaving = Arc::new(Mutex::new(false));

		let handle = RunHandle {
			requests,
			ended: watcher,
			leaving: Arc::clone(&leaving),
			secret,
			plugin: record.plugin().to_owned(),
			plugin_failures,
		};

		let run = Self {
			agent: record.details().agent,
			record,
			plugins,
			sessions,
			options,
			process,
			requests: receiver,
			ended,
			leaving,
			output_open: true,
			exit: None,
			started: false,
			plugin_usable: true,
			ending: None,
			kill_at: None,
			drain_until: None,
			leaves_at: None,
			notice: WaitingNotice::NotNeeded,
			effort: None,
			held: VecDeque::new(),
		};

		return (run, handle);
	}

	/// Carries out `actions`, which the driver returned when the session
	/// started, then handles the events of the agent until its process ends.
	///
	/// Between the two, the driver gets the value that the session showed last
	/// for each of its configuration options, so that the agent of a session
	/// that resumes runs with what the person picked (T-0067). The requests
	/// that wait in the queue come after them.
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

		let start_deadline = Instant::now() + self.options.start_limit;

		while self.exit.is_none() || self.output_open {
			if self.ask_for_effort().await {
				continue;
			}

			// The next prompt of the queue comes before any request, so nothing starts a turn between the two.
			let prompt = self.next_prompt();

			self.tell_ended_turn();

			if let Some(prompt) = prompt {
				self.send(prompt).await;

				continue;
			}

			if self.effort.is_none()
				&& let Some(request) = self.held.pop_front()
			{
				self.on_request(Some(request)).await;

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

			let effort_until = self.effort.as_ref().and_then(EffortPick::ends_at);
			let kill_at = self.kill_at;
			let drain_until = self.drain_until;
			let accepting = !self.requests.is_closed();

			tokio::select! {
				biased;

				line = self.process.output.recv(), if self.output_open => self.on_line(line).await,
				status = self.process.child.wait(), if self.exit.is_none() => self.on_exit(status),
				request = self.requests.recv(), if accepting => self.on_request(request).await,
				() = sleep_until(start_deadline), if !self.started && self.ending.is_none() => self.on_start_limit(),
				() = sleep_until(kill_at.unwrap_or(start_deadline)), if kill_at.is_some() => {
					self.process.kill();
					self.kill_at = None;
				}
				() = sleep_until(leaves_at.unwrap_or(start_deadline)), if leaves_at.is_some() => self.leave(),
				() = sleep_until(effort_until.unwrap_or(start_deadline)), if effort_until.is_some() => {
					self.end_effort(false);
				}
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

		if self.output_open {
			self.drain_until = Some(Instant::now() + OUTPUT_DRAIN);
		}
	}

	async fn on_request(&mut self, request: Option<Request>) {
		let Some(request) = request else {
			// The sessions of the host are gone, so nothing will ask for the
			// agent again.
			self.end(Ending::HostStopping);

			return;
		};

		// Whoever asks needs the agent, which rests from now on again.
		self.leaves_at = None;

		// A turn that started now would run with another effort than the person sees. In a turn that runs already, the
		// request only changes the queue.
		if self.effort.is_some()
			&& self.ending.is_none()
			&& self.record.turn() == TurnState::Idle
			&& request.can_start_turn()
		{
			self.held.push_back(request);

			return;
		}

		match request {
			Request::Prompt { prompt, reply } => self.prompt(prompt, reply).await,
			Request::TakeReports { reply } => {
				if self.ending.is_some() || self.exit.is_some() {
					return;
				}

				let _ = reply.send(());

				if let Some(prompt) = self.record.next_reports() {
					self.send(prompt).await;
				}
			}
			Request::Cancel { stopper, reply } => {
				self.record.note_stop(stopper);
				self.record.forget_sent_now();
				self.cancel().await;

				let _ = reply.send(());
			}
			Request::ContinueQueue { reply } => self.continue_queue(reply).await,
			Request::SendNow { message, reply } => self.send_now(&message, reply).await,
			Request::Configure { option, value, effort, reply } => self.configure(option, value, effort, reply).await,
			Request::Answer { answer, by } => self.answer(*answer, by).await,
			Request::Close => self.end(Ending::Requested),
			// The loop looks at the session after each request.
			Request::Settled => {}
			Request::HostStopping => {
				self.record.end_turn(Some(StopReason::HostStopped));
				self.end(Ending::HostStopping);
			}
			Request::PluginOff => {
				self.record.note_stop(Stopper::Person);
				self.record.forget_sent_now();
				self.record.end_turn(Some(StopReason::Cancelled));
				self.end(Ending::PluginOff);
			}
			Request::PluginFailed { error } => {
				self.plugin_usable = false;
				self.end(Ending::Failed);
				self.record.set_error(Some(error));
			}
		}
	}

	async fn configure(
		&mut self,
		option: ConfigurationOptionIdentifier,
		value: ConfigurationOptionValue,
		effort: Option<String>,
		reply: oneshot::Sender<Result<(), SessionSetConfigurationOptionError>>,
	) {
		if self.ending.is_some() {
			let _ = reply.send(Err(self.not_open().into()));

			return;
		}

		if let Err(error) = self.record.check_configuration(&option, &value) {
			let _ = reply.send(Err(error));

			return;
		}

		let category = self.record.category_of(&option);

		let pick = match (effort, &category, &value) {
			(None, ..) => None,
			(Some(effort), Some(ConfigurationOptionCategory::Model), ConfigurationOptionValue::Select(model)) => {
				Some((model.value.clone(), effort))
			}
			// Only a model has an effort.
			_ => {
				let session = self.record.identifier().clone();
				let _ = reply.send(Err(ConfigurationOptionValueInvalid { session, option }.into()));

				return;
			}
		};

		// The person picked something else meanwhile, so nobody waits for the effort of before any more.
		if matches!(category, Some(ConfigurationOptionCategory::Model | ConfigurationOptionCategory::ThinkingLevel)) {
			self.end_effort(true);
		}

		self.record.hold_agent();

		self.command(&DriverCommand::ChangeConfiguration { option, value }).await;

		let Some((model, effort)) = pick else {
			let _ = reply.send(Ok(()));

			return;
		};

		self.effort =
			Some(EffortPick { model, effort, step: Step::Model, waits_until: None, doubts_until: None, reply });

		// The session can run on the model already, and then the driver may have nothing new to say.
		self.read_effort(false);
	}

	/// Looks at what the options of the session say about the effort that was picked.
	/// `repeated` says that the driver gave the options of before again.
	fn read_effort(&mut self, repeated: bool) {
		let Some(pick) = &self.effort else {
			return;
		};

		let reading = self
			.record
			.read_options(|options| return effort::read(&pick.step, (&pick.model, &pick.effort), options, repeated));

		if reading == Reading::Set {
			self.end_effort(true);

			return;
		}

		let doubt = self.options.effort_doubt;

		let Some(pick) = &mut self.effort else {
			return;
		};

		pick.doubts_until = (reading == Reading::Doubtful).then(|| return Instant::now() + doubt);

		if let Reading::OnModel(option) = reading {
			pick.step = Step::ReadyForEffort(option);
		}
	}

	/// Asks the agent for the effort that was picked, once it runs on its model. Says
	/// whether it did.
	async fn ask_for_effort(&mut self) -> bool {
		if self.ending.is_some() {
			return false;
		}

		let Some(pick) = &mut self.effort else {
			return false;
		};

		let Step::ReadyForEffort(option) = &pick.step else {
			return false;
		};

		let option = option.clone();
		let value = ConfigurationOptionValue::Select(SelectValue { value: pick.effort.clone() });

		pick.step = Step::Effort;
		self.command(&DriverCommand::ChangeConfiguration { option, value }).await;

		return true;
	}

	/// The pick of an effort is over. Whoever picked hears it, and the turns that
	/// waited for it can start.
	fn end_effort(&mut self, is_set: bool) {
		let Some(EffortPick { model, effort, reply, .. }) = self.effort.take() else {
			return;
		};

		let session = self.record.identifier().clone();
		let result = if is_set { Ok(()) } else { Err(EffortNotSet { session, model, effort }.into()) };

		let _ = reply.send(result);
	}

	async fn prompt(
		&mut self,
		prompt: CheckedPrompt,
		reply: oneshot::Sender<Result<SessionPromptResult, PromptNotTaken>>,
	) {
		if self.ending.is_some() {
			let _ = reply.send(Err(PromptNotTaken::NotOpen));

			return;
		}

		if self.record.turn() != TurnState::Idle || self.record.keeps_waiting(&prompt) {
			let result = self
				.record
				.queue_prompt(&prompt)
				.map(|message| return SessionPromptResult { message, queued: true })
				.map_err(PromptNotTaken::QueueFull);

			let _ = reply.send(result);

			return;
		}

		let message = self.record.start_prompt(&prompt);
		let _ = reply.send(Ok(SessionPromptResult { message, queued: false }));

		self.send(prompt.blocks).await;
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

	async fn continue_queue(&mut self, reply: oneshot::Sender<Result<(), RequestFailure<QueueContinueError>>>) {
		if self.ending.is_some() {
			let _ = reply.send(Err(RequestFailure::rejected(self.not_open())));

			return;
		}

		match self.record.continue_queue(|| return self.models()) {
			Ok(prompt) => {
				let _ = reply.send(Ok(()));

				if let Some(prompt) = prompt {
					self.send(prompt).await;
				}
			}
			Err(error) => {
				let _ = reply.send(Err(error));
			}
		}
	}

	async fn send_now(
		&mut self,
		message: &MessageIdentifier,
		reply: oneshot::Sender<Result<(), RequestFailure<QueueSendNowError>>>,
	) {
		if self.ending.is_some() {
			let _ = reply.send(Err(RequestFailure::rejected(self.not_open())));

			return;
		}

		match self.record.send_now(message, || return self.models()) {
			Ok(prompt) => {
				let _ = reply.send(Ok(()));

				match prompt {
					Some(prompt) => self.send(prompt).await,
					None => self.cancel().await,
				}
			}
			Err(error) => {
				let _ = reply.send(Err(error));
			}
		}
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
		let may_leave = self.ending.is_none() && self.effort.is_none() && self.record.may_rest_without_agent();

		// An agent can say nothing about its options before its turn ends.
		let rests = self.ending.is_none() && self.record.turn() == TurnState::Idle;

		if let Some(pick) = &mut self.effort {
			let limit = self.options.effort_limit;

			pick.waits_until = rests.then(|| return pick.waits_until.unwrap_or(now + limit));
		}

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
			if self.effort.is_some() {
				return None;
			}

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

	/// Gives the driver a prompt, with what the agent has to know about its worktrees after
	/// it. The transcript has only what the person wrote.
	async fn send(&mut self, mut prompt: Vec<PromptContent>) {
		let sessions = self.sessions.upgrade();
		let line = sessions
			.as_ref()
			.and_then(|sessions| return sessions.worktree_line(&self.record));
		let tells = line.is_some();

		prompt.extend(line.map(|line| return PromptContent::Text(TextContent::new(line))));

		self.command(&DriverCommand::Prompt(prompt)).await;

		if let Some(sessions) = sessions.filter(|_| return tells) {
			sessions.note_told(&self.record);
		}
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
				DriverAction::Emit(update) => self.emit(*update),
				DriverAction::Write(bytes) => self.process.write(bytes),
				DriverAction::AskPermission(request) => self.record.ask(&Ask::Permission(*request)),
				DriverAction::AskQuestion(question) => self.record.ask(&Ask::Question(*question)),
				DriverAction::EndTurn(reason) => self.record.end_turn(reason),
				DriverAction::SignInRequired(hint) => self.sign_in_required(hint),
				DriverAction::Stop => self.end(Ending::Requested),
			}
		}
	}

	/// Takes an update of the driver, and with new options what they say about an effort
	/// that was picked.
	fn emit(&mut self, update: Update) {
		let Update::SessionConfigurationOptions(given) = &update else {
			self.record.apply_driver_update(update);

			return;
		};

		let repeated = self
			.record
			.read_options(|options| return *options == *given.configuration_options);

		self.record.apply_driver_update(update);
		self.read_effort(repeated);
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

	/// Ends the agent because the session needs it no longer. A request that waits
	/// goes first, because it can be a prompt.
	fn leave(&mut self) {
		let mut leaving = lock(&self.leaving);

		if !self.requests.is_empty() {
			return;
		}

		*leaving = true;
		drop(leaving);

		self.record.write_event("agent-leaves", &[]);
		self.end(Ending::Requested);
	}

	/// Ends the agent's process: at once after a failure, and after the grace
	/// of the options otherwise. The first reason stays.
	fn end(&mut self, ending: Ending) {
		if self.ending.is_some() || self.exit.is_some() {
			self.ending.get_or_insert(ending);

			return;
		}

		self.ending = Some(ending);
		self.record.write_event("agent-ends", &[("why", Detail::Word(ending.as_str()))]);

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

		// A signal gives no code, and so does a process that the host could not wait for.
		let code = status.and_then(|status| return status.code()).unwrap_or(-1);

		self.record.write_event("agent-ended", &[("code", Detail::Number(code.into()))]);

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

		self.refuse_requests();
		self.ended.send_replace(true);
	}

	/// Drops the requests that wait and those that come later, so that whoever waits
	/// for a reply hears that none comes.
	///
	/// This takes the lock that a sender holds. Without it, a request that is sent
	/// while the channel closes can stay in it, and the reply with it, for as long as
	/// the host keeps the handle of this run.
	fn refuse_requests(&mut self) {
		let sending = lock(&self.leaving);

		self.requests.close();

		while self.requests.try_recv().is_ok() {}

		drop(sending);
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

/// Locks a flag. Each change is one assignment, so a panic leaves it usable.
fn lock(flag: &Mutex<bool>) -> MutexGuard<'_, bool> {
	return flag.lock().unwrap_or_else(PoisonError::into_inner);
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
