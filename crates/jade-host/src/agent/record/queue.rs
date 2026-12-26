//! The prompts that wait for the turn of a session to end (T-0021).
//!
//! A prompt is in the queue or in the transcript, and never in both. One update
//! takes it from the first to the second when its turn starts, and the store
//! saves that in one transaction. The agent gets the prompt after it. So a host
//! that crashes at any moment finds each prompt in one of the two: one that
//! waits still waits, in a paused queue, and one that may have reached the agent
//! is in the transcript, with its turn interrupted, and nothing sends it again.
//!
//! A prompt of the person goes before those of other sessions, so that no agent
//! makes the person wait. The reports of the sessions that this one started wait
//! beside the prompts and go after them, as [`report`](super::report) says.
//!
//! Every turn that another session starts counts. After as many in a row as the
//! host lets, the next one waits in a paused queue for the person, so that sessions
//! that answer each other stop. Each session counts its own wakes, and only a word
//! of the person to that session starts from zero.

use super::RecordState;
use super::SessionRecord;
use super::TurnStart;
use super::running_prompt;
use crate::agent::identifier::random_identifier;
use crate::agent::prompt::CheckedPrompt;
use crate::agent::prompt::length_of;
use crate::session_store::Besides;
use crate::session_store::RequestFailure;
use crate::session_store::StoreError;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jade_protocol::AgentModel;
use jade_protocol::ContentBlock;
use jade_protocol::ImageContent;
use jade_protocol::MAXIMUM_PROMPT_LENGTH;
use jade_protocol::MAXIMUM_QUEUED_PROMPTS;
use jade_protocol::MessageIdentifier;
use jade_protocol::PromptContent;
use jade_protocol::PromptImage;
use jade_protocol::PromptQueue;
use jade_protocol::QueueContinueError;
use jade_protocol::QueueEditError;
use jade_protocol::QueueEditParameters;
use jade_protocol::QueueMoveParameters;
use jade_protocol::QueuePause;
use jade_protocol::QueueSendNowError;
use jade_protocol::QueueUpdate;
use jade_protocol::QueuedContent;
use jade_protocol::QueuedPrompt;
use jade_protocol::QueuedPromptUpdate;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::Update;
use jade_protocol::method::MethodError;
use jade_protocol::method::reason::ImageNotFound;
use jade_protocol::method::reason::ImageTypeNotTaken;
use jade_protocol::method::reason::ImagesNotTaken;
use jade_protocol::method::reason::PromptTooLarge;
use jade_protocol::method::reason::QueueFull;
use jade_protocol::method::reason::QueuedPromptNotFound;

/// Why a prompt of the queue cannot go to the agent now. It stays in the queue.
enum NotSent {
	ImagesNotTaken(ImagesNotTaken),
	ImageTypeNotTaken(ImageTypeNotTaken),
	Store(StoreError),
}

/// What became of a prompt that the person sent now.
pub(in crate::agent) enum SentNow {
	/// Its turn started, with these blocks for the agent.
	Started(Vec<PromptContent>),

	/// It goes after the turn of this prompt, which the caller cancels. Without one, a
	/// turn just ended.
	After(Option<MessageIdentifier>),
}

impl NotSent {
	/// What the queue says about it.
	const fn pause(&self) -> QueuePause {
		return match self {
			Self::ImagesNotTaken(_) | Self::ImageTypeNotTaken(_) => QueuePause::ImagesNotTaken,
			Self::Store(_) => QueuePause::NotReadable,
		};
	}
}

impl<E> From<NotSent> for RequestFailure<E>
where
	E: MethodError + From<ImagesNotTaken> + From<ImageTypeNotTaken>,
{
	fn from(reason: NotSent) -> Self {
		return match reason {
			NotSent::ImagesNotTaken(reason) => Self::rejected(reason),
			NotSent::ImageTypeNotTaken(reason) => Self::rejected(reason),
			NotSent::Store(error) => Self::Store(error),
		};
	}
}

impl SessionRecord {
	/// Adds a prompt to the queue, and returns the identifier that its message will
	/// have. One of the person goes after their others and before those of other
	/// sessions, unless the person moved one of those up. Any other goes to the end.
	///
	/// # Errors
	///
	/// Fails when the queue takes no more prompts. The person has as many places as
	/// the other sessions together, so that no agent takes theirs.
	pub(super) fn queue_prompt(
		&self,
		state: &mut RecordState,
		prompt: &CheckedPrompt,
	) -> Result<MessageIdentifier, QueueFull> {
		let prompts = &state.cache.content().queue().prompts;

		let taken = prompts
			.iter()
			.filter(|waiting| return waiting.senders.is_empty() == prompt.senders.is_empty())
			.count();

		if taken >= MAXIMUM_QUEUED_PROMPTS {
			return Err(QueueFull { session: self.identifier.clone(), maximum: MAXIMUM_QUEUED_PROMPTS });
		}

		let place = place_of_person(prompts).filter(|_| return prompt.senders.is_empty());
		let message = MessageIdentifier::new(random_identifier());
		let mut updates = Vec::with_capacity(2);

		updates.push(Update::SessionQueuedPrompt(QueuedPromptUpdate {
			session: self.identifier.clone(),
			message: message.clone(),
			content: prompt.content.clone(),
			senders: prompt.senders.clone(),
		}));

		if let Some(place) = place {
			let mut prompts = order(state);
			let PromptQueue { reports, paused, .. } = state.cache.content().queue().clone();

			prompts.insert(place, message.clone());
			updates.push(self.queue_update(state, prompts, reports, paused));
		}

		let besides = Besides { images: &prompt.images, ..Besides::default() };

		state.cache.publish_together(&updates, besides);

		// Only a prompt that is held back joins the queue of a session that rests.
		if !prompt.senders.is_empty() && state.cache.details().state != SessionState::Working {
			self.brake(state);
		}

		return Ok(message);
	}

	/// Replaces the content of a prompt that waits.
	///
	/// # Errors
	///
	/// Fails when the queue does not have the prompt, when the prompt does not
	/// have one of the images, and when the new content is too long.
	pub(in crate::agent) fn edit_queued_prompt(&self, parameters: &QueueEditParameters) -> Result<(), QueueEditError> {
		let mut state = self.lock();
		let position = self.find(&mut state, &parameters.message)?;
		let held = &state.cache.content().queue().prompts[position].content;

		let content = parameters
			.content
			.iter()
			.map(|block| {
				return match block {
					QueuedContent::Text(text) => Ok(ContentBlock::Text(text.clone())),
					QueuedContent::Image(kept) => images_in(held)
						.find(|(_, image)| return image.image == kept.image)
						.map(|(_, image)| return ContentBlock::Image(image.clone()))
						.ok_or_else(|| {
							return ImageNotFound { session: self.identifier.clone(), image: kept.image.clone() };
						}),
					QueuedContent::Unknown(unknown) => Ok(ContentBlock::Unknown(unknown.clone())),
				};
			})
			.collect::<Result<Vec<_>, _>>()?;

		let length = length_of(&content);

		if length > MAXIMUM_PROMPT_LENGTH {
			return Err(PromptTooLarge { length, maximum: MAXIMUM_PROMPT_LENGTH }.into());
		}

		if content != *held {
			state.cache.publish(&Update::SessionQueuedPrompt(QueuedPromptUpdate {
				session: self.identifier.clone(),
				message: parameters.message.clone(),
				content,
				senders: Vec::new(),
			}));
		}

		drop(state);

		return Ok(());
	}

	/// Removes a prompt that waits, with its images.
	///
	/// # Errors
	///
	/// Fails when the queue does not have the prompt.
	pub(in crate::agent) fn remove_queued_prompt(
		&self,
		message: &MessageIdentifier,
	) -> Result<(), QueuedPromptNotFound> {
		let mut state = self.lock();
		let position = self.find(&mut state, message)?;
		let mut order = order(&mut state);

		order.remove(position);

		if state.sent_now.as_ref() == Some(message) {
			state.sent_now = None;
		}

		self.arrange(&mut state, order);
		drop(state);

		return Ok(());
	}

	/// Moves a prompt that waits before another one, or to the end of the queue.
	///
	/// # Errors
	///
	/// Fails with the prompt that the queue does not have.
	pub(in crate::agent) fn move_queued_prompt(
		&self,
		parameters: &QueueMoveParameters,
	) -> Result<(), QueuedPromptNotFound> {
		let QueueMoveParameters { message, before, .. } = parameters;

		let mut state = self.lock();
		let from = self.find(&mut state, message)?;

		let mut to = match before {
			Some(before) => self.find(&mut state, before)?,
			None => state.cache.content().queue().prompts.len(),
		};

		// The places after the prompt move up when it leaves its own.
		if to > from {
			to -= 1;
		}

		let mut order = order(&mut state);
		let moved = order.remove(from);

		order.insert(to, moved);
		self.arrange(&mut state, order);
		drop(state);

		return Ok(());
	}

	/// Removes the prompts that other sessions wrote.
	pub(super) fn drop_prompts_of_sessions(&self, state: &mut RecordState) {
		let of_person = state
			.cache
			.content()
			.queue()
			.prompts
			.iter()
			.filter(|prompt| return prompt.senders.is_empty())
			.map(|prompt| return prompt.message.clone())
			.collect();

		self.arrange(state, of_person);
	}

	/// Removes every prompt that waits, as when the person deletes the session.
	pub(in crate::agent) fn empty_queue(&self) {
		let mut state = self.lock();

		state.sent_now = None;
		self.arrange(&mut state, Vec::new());
		drop(state);
	}

	/// Checks that a prompt waits in the queue.
	///
	/// # Errors
	///
	/// Fails when the queue does not have it.
	pub(in crate::agent) fn check_queued(&self, message: &MessageIdentifier) -> Result<(), QueuedPromptNotFound> {
		return self.find(&mut self.lock(), message).map(drop);
	}

	/// Whether a turn ended and the queue is about to go on.
	#[cfg(test)]
	pub(in crate::agent) fn goes_on(&self) -> bool {
		return self.lock().goes_on;
	}

	#[cfg(test)]
	pub(in crate::agent) fn queued_prompts(&self) -> Vec<MessageIdentifier> {
		return order(&mut self.lock());
	}

	/// Whether the queue waits for the person.
	pub(in crate::agent) fn is_queue_paused(&self) -> bool {
		return self.lock().cache.content().queue().paused.is_some();
	}

	/// Lets a paused queue go on that has neither a prompt nor a report, so no agent
	/// has to start for it. Returns whether it did.
	pub(in crate::agent) fn continue_empty_queue(&self) -> bool {
		let mut state = self.lock();

		state.wakes = 0;
		self.find_reports(&mut state);

		if !state.cache.content().queue().is_empty() {
			return false;
		}

		self.pause(&mut state, None);
		drop(state);

		return true;
	}

	/// The agent could not start for the reports that wait, so they wait for the
	/// person, who sees `problem`.
	pub(in crate::agent) fn hold_reports(&self, problem: String) {
		let mut state = self.lock();

		// A start that failed says more about it.
		if state.cache.details().error.is_none() {
			self.show_error(&mut state, Some(SessionError::new(problem)));
		}

		self.pause(&mut state, Some(QueuePause::TurnNotFinished));
		drop(state);
	}

	/// Lets a paused queue go on. Starts the turn of the first prompt, or of the
	/// reports when no prompt waits, and returns its blocks for the agent. Returns
	/// nothing when a turn runs, after which the queue goes on, and when nothing
	/// waits.
	///
	/// `models` gives the ones in the list of the agent, and is asked only for a
	/// prompt with images.
	///
	/// # Errors
	///
	/// Fails when the first prompt cannot go to the agent. The queue stays paused
	/// then.
	pub(in crate::agent) fn continue_queue(
		&self,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<Option<Vec<PromptContent>>, RequestFailure<QueueContinueError>> {
		let mut state = self.lock();

		state.wakes = 0;

		if state.cache.details().state == SessionState::Working {
			self.pause(&mut state, None);

			return Ok(None);
		}

		let Some(next) = state.cache.content().queue().prompts.first().cloned() else {
			self.pause(&mut state, None);

			return Ok(self.take_reports(&mut state));
		};

		let blocks = match self.read_blocks(&mut state, &next, models) {
			Ok(blocks) => blocks,
			Err(reason) => {
				self.hold(&mut state, &reason);

				return Err(reason.into());
			}
		};

		self.pause(&mut state, None);
		self.start_turn(&mut state, next.into());
		drop(state);

		return Ok(Some(blocks));
	}

	/// Sends a prompt that waits before the others. Starts its turn, or lets it go
	/// after the one that runs, as [`next_prompt`](Self::next_prompt) then does.
	///
	/// # Errors
	///
	/// Fails when the queue does not have the prompt, and when the prompt cannot
	/// go to the agent. Nothing changes then.
	pub(in crate::agent) fn send_now(
		&self,
		message: &MessageIdentifier,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<SentNow, RequestFailure<QueueSendNowError>> {
		let mut state = self.lock();
		let position = self.find(&mut state, message).map_err(RequestFailure::rejected)?;
		let prompt = state.cache.content().queue().prompts[position].clone();

		state.wakes = 0;

		if state.cache.details().state == SessionState::Working {
			self.check_images(&mut state, &prompt.content, models)?;

			// Every client sees that it goes next.
			let mut order = order(&mut state);
			order[..=position].rotate_right(1);

			self.arrange(&mut state, order);
			state.sent_now = Some(message.clone());

			return Ok(SentNow::After(running_prompt(&mut state)));
		}

		let blocks = self.read_blocks(&mut state, &prompt, models)?;

		self.start_turn(&mut state, prompt.into());
		drop(state);

		return Ok(SentNow::Started(blocks));
	}

	/// The person answered the agent, so other sessions start to count again.
	pub(in crate::agent) fn hear_person(&self) {
		self.lock().wakes = 0;
	}

	/// Whether other sessions woke the agent as many times in a row as the host lets.
	pub(super) fn was_woken_too_often(&self, state: &RecordState) -> bool {
		return state.wakes >= self.settings.wakes_in_a_row();
	}

	/// Pauses the queue when other sessions woke the agent too often in a row, also one
	/// that is paused for another reason, because only the person goes on then. Returns
	/// whether they did. The caller has something that would wake it again.
	pub(super) fn brake(&self, state: &mut RecordState) -> bool {
		if !self.was_woken_too_often(state) {
			return false;
		}

		self.find_reports(state);
		self.pause(state, Some(QueuePause::WokenTooOften));

		return true;
	}

	/// The person cancels the turn, and with it a prompt that was to go after it.
	/// That one stays in the queue.
	pub(in crate::agent) fn forget_sent_now(&self) {
		self.lock().sent_now = None;
	}

	/// The prompt that follows the turn that ended, or the reports when none waits,
	/// for the agent. Its turn starts. Nothing when none follows. When the next one
	/// cannot go, the queue pauses, and the session no longer works.
	pub(in crate::agent) fn next_prompt(&self, models: impl FnOnce() -> Vec<AgentModel>) -> Option<Vec<PromptContent>> {
		let mut state = self.lock();

		if !std::mem::take(&mut state.goes_on) {
			return None;
		}

		let sent_now = state.sent_now.take();
		let queue = state.cache.content().queue();

		// A person can remove the prompt that was sent now until here, and then a paused queue has nothing to send.
		let position = sent_now
			.as_ref()
			.map_or_else(|| return queue.paused.is_none().then_some(0), |message| return queue.position(message));

		let is_paused = queue.paused.is_some();
		let next = position.and_then(|position| return queue.prompts.get(position)).cloned();

		let blocks = match next {
			Some(next) if sent_now.is_none() && !next.senders.is_empty() && self.brake(&mut state) => None,
			Some(next) => self.start_queued(&mut state, next, models),
			None if is_paused => None,
			None => self.take_reports(&mut state),
		};

		if blocks.is_none() {
			self.rest(&mut state);
		}

		drop(state);

		return blocks;
	}

	/// Starts the turn of a prompt that waited, and returns its blocks for the
	/// agent. When it cannot go, the queue pauses.
	fn start_queued(
		&self,
		state: &mut RecordState,
		prompt: QueuedPrompt,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Option<Vec<PromptContent>> {
		let blocks = self
			.read_blocks(state, &prompt, models)
			.inspect_err(|reason| return self.hold(state, reason))
			.ok()?;

		self.start_turn(state, prompt.into());

		return Some(blocks);
	}

	/// No agent is left to take the prompt that was to follow the turn. The queue
	/// pauses with `pause`, and the session no longer works.
	pub(in crate::agent) fn stop_queue(&self, pause: QueuePause) {
		let mut state = self.lock();

		if !std::mem::take(&mut state.goes_on) {
			return;
		}

		state.sent_now = None;
		self.pause(&mut state, Some(pause));
		self.rest(&mut state);
		drop(state);
	}

	/// Decides what the queue does after the turn that ended.
	///
	/// Only a turn that finished lets it go on. After any other ending the next
	/// prompt, which was written for a state that did not come, waits until the
	/// person continues the queue. An agent that gives no reason had a failure
	/// that it did not name.
	///
	/// Reports wait the same way, also those that did not come yet: a person who
	/// stops a session does not want it to be woken a moment later.
	pub(super) fn follow_turn(&self, state: &mut RecordState) {
		self.find_reports(state);

		let reason = state.cache.content().turn().stop_reason.clone();
		let agent_left = matches!(reason, Some(StopReason::AgentExited | StopReason::HostStopped));

		if state.sent_now.is_some() && !agent_left {
			state.goes_on = true;

			return;
		}

		state.sent_now = None;

		let queue = state.cache.content().queue();

		if queue.paused.is_some() {
			return;
		}

		let pause = match reason {
			Some(StopReason::TurnEnded) => {
				state.goes_on = !queue.is_empty();

				return;
			}
			Some(StopReason::HostStopped) => QueuePause::HostStopped,
			_ => QueuePause::TurnNotFinished,
		};

		self.pause(state, Some(pause));
	}

	/// The blocks of a prompt as the agent gets them, with the bytes of its
	/// images.
	fn read_blocks(
		&self,
		state: &mut RecordState,
		prompt: &QueuedPrompt,
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<Vec<PromptContent>, NotSent> {
		self.check_images(state, &prompt.content, models)?;

		let mut blocks = Vec::with_capacity(prompt.content.len());

		for block in &prompt.content {
			blocks.push(match block {
				ContentBlock::Text(text) => PromptContent::Text(text.clone()),
				ContentBlock::Image(image) => {
					let stored = state
						.cache
						.image(&image.image)
						.and_then(|stored| {
							return stored.ok_or_else(|| return StoreError::MissingImage(image.image.clone()));
						})
						.map_err(NotSent::Store)?;

					PromptContent::Image(PromptImage {
						media_type: stored.media_type,
						data: BASE64_STANDARD.encode(stored.bytes),
					})
				}
				ContentBlock::Unknown(unknown) => PromptContent::Unknown(unknown.clone()),
				// Only an agent thinks, so no prompt has such a block.
				ContentBlock::Thinking(_) => continue,
			});
		}

		return Ok(blocks);
	}

	/// Checks that the session takes the images of `content` now. The person can
	/// have changed the model since the prompt joined the queue.
	fn check_images(
		&self,
		state: &mut RecordState,
		content: &[ContentBlock],
		models: impl FnOnce() -> Vec<AgentModel>,
	) -> Result<(), NotSent> {
		if images_in(content).next().is_none() {
			return Ok(());
		}

		let support = self.images_taken_in(state, &models()).map_err(NotSent::ImagesNotTaken)?;

		let refused = images_in(content).find(|(_, image)| return !support.media_types.contains(&image.media_type));

		return refused.map_or(Ok(()), |(position, image)| {
			let media_type = image.media_type.clone();

			return Err(NotSent::ImageTypeNotTaken(ImageTypeNotTaken {
				position,
				media_type,
				media_types: support.media_types,
			}));
		});
	}

	/// Pauses the queue because its next prompt cannot go for `reason`.
	fn hold(&self, state: &mut RecordState, reason: &NotSent) {
		if let NotSent::Store(error) = reason {
			let message = format!("the host could not read the next prompt of the queue: {error}");

			self.show_error(state, Some(SessionError::new(message)));
		}

		self.pause(state, Some(reason.pause()));
	}

	/// The place of a prompt in the queue.
	fn find(&self, state: &mut RecordState, message: &MessageIdentifier) -> Result<usize, QueuedPromptNotFound> {
		return state
			.cache
			.content()
			.queue()
			.position(message)
			.ok_or_else(|| return QueuedPromptNotFound { session: self.identifier.clone(), message: message.clone() });
	}

	/// Gives the queue the prompts of `order`, and drops the others.
	fn arrange(&self, state: &mut RecordState, order: Vec<MessageIdentifier>) {
		let PromptQueue { reports, paused, .. } = state.cache.content().queue().clone();

		self.publish_queue(state, order, reports, paused);
	}

	/// Pauses the queue, or lets it go on. An empty queue has nothing to pause.
	pub(super) fn pause(&self, state: &mut RecordState, paused: Option<QueuePause>) {
		let order = order(state);
		let reports = state.cache.content().queue().reports.clone();

		self.publish_queue(state, order, reports, paused);
	}

	/// The update that ends the pause of the queue when the turn of `message`
	/// starts, or nothing when the pause stays.
	///
	/// The person who writes, or whose session writes, is back, so what other
	/// sessions sent need not wait for them any longer. The prompts of the person
	/// do, because they wrote them for a state that did not come (D-0158).
	pub(super) fn pause_ends_with(&self, state: &mut RecordState, message: &MessageIdentifier) -> Option<Update> {
		let queue = state.cache.content().queue();
		let mut others = queue.prompts.iter().filter(|prompt| return prompt.message != *message);

		if queue.paused.is_none() || others.any(|prompt| return prompt.senders.is_empty()) {
			return None;
		}

		// The message itself says it when it leaves nothing.
		if queue.reports.is_empty() && queue.prompts.len() == 1 && queue.position(message).is_some() {
			return None;
		}

		let prompts = order(state);
		let reports = state.cache.content().queue().reports.clone();

		return Some(self.queue_update(state, prompts, reports, None));
	}

	fn queue_update(
		&self,
		state: &RecordState,
		prompts: Vec<MessageIdentifier>,
		reports: Vec<SessionIdentifier>,
		paused: Option<QueuePause>,
	) -> Update {
		let wakes = (paused == Some(QueuePause::WokenTooOften)).then_some(state.wakes);

		return Update::SessionQueue(QueueUpdate { session: self.identifier.clone(), prompts, reports, paused, wakes });
	}

	/// Publishes the order of the queue, its reports and its pause, when they
	/// change. A queue with nothing in it is paused only while a report can come.
	pub(super) fn publish_queue(
		&self,
		state: &mut RecordState,
		prompts: Vec<MessageIdentifier>,
		reports: Vec<SessionIdentifier>,
		paused: Option<QueuePause>,
	) {
		let has_nothing = prompts.is_empty() && reports.is_empty();
		let paused = paused.filter(|_| return !has_nothing || self.expects_reports(state));

		let is_same_order = prompts == order(state);
		let queue = state.cache.content().queue();

		if is_same_order && reports == queue.reports && paused == queue.paused {
			return;
		}

		let update = self.queue_update(state, prompts, reports, paused);

		state.cache.publish(&update);
	}
}

impl From<QueuedPrompt> for TurnStart<'_> {
	fn from(prompt: QueuedPrompt) -> Self {
		let QueuedPrompt { message, content, senders } = prompt;

		return Self { senders, ..Self::new(message, content) };
	}
}

/// The prompts that wait, in the order they run.
pub(super) fn order(state: &mut RecordState) -> Vec<MessageIdentifier> {
	return state
		.cache
		.content()
		.queue()
		.prompts
		.iter()
		.map(|prompt| return prompt.message.clone())
		.collect();
}

/// Where a new prompt of the person goes, or nothing when that is the end.
fn place_of_person(prompts: &[QueuedPrompt]) -> Option<usize> {
	let place = prompts
		.iter()
		.rposition(|waiting| return waiting.senders.is_empty())
		.map_or(0, |last| return last + 1);

	return (place < prompts.len()).then_some(place);
}

/// The images among the blocks of a prompt, each with its place, from 0.
fn images_in(content: &[ContentBlock]) -> impl Iterator<Item = (usize, &ImageContent)> {
	return content.iter().enumerate().filter_map(|(position, block)| {
		return match block {
			ContentBlock::Image(image) => Some((position, image)),
			_ => None,
		};
	});
}
