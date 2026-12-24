use super::action::Action;
use super::record::AgentEnd;
use super::record::AgentSettled;
use super::record::Block;
use super::record::Content;
use super::record::Message;
use super::record::MessageUpdate;
use super::record::Record;
use super::record::StreamEvent;
use super::session::Session;
use jade_protocol::ConfigurationOptionsUpdate;
use jade_protocol::ContentBlock;
use jade_protocol::Cost;
use jade_protocol::MessageChunk;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::Update;
use jade_protocol::Usage;
use jade_protocol::UsageUpdate;

/// How Pi names the stop reason of an assistant message that hit the limit of
/// its output.
const LIMIT_STOP: &str = "length";

impl Session {
	/// Translates one record of Pi's standard output.
	pub(super) fn handle(&mut self, record: Record) -> Vec<Action> {
		return match record {
			Record::Response(response) => self.on_response(response),
			Record::AgentEnd(end) => self.on_agent_end(&end),
			Record::AgentSettled(settled) => self.on_settled(&settled),
			Record::MessageStart { message } => self.on_message_start(&message),
			Record::MessageUpdate(update) => self.on_message_update(update),
			Record::MessageEnd { message } => self.on_message_end(&message),
			Record::ToolExecutionStart(execution) => self.on_tool_execution_start(&execution),
			Record::ToolExecutionUpdate(execution) => self.on_tool_execution_update(&execution),
			Record::ToolExecutionEnd(execution) => self.on_tool_execution_end(&execution),
			Record::SessionNameChanged { name } => self.on_name_changed(name),
			Record::ThinkingLevelChanged { level } => {
				self.configuration.set_thinking_level(level);

				self.configuration_actions()
			}
			Record::ExtensionUiRequest(request) => self.on_dialog_request(request),
			Record::Other => Vec::new(),
		};
	}

	/// The update of the configuration options, once the driver knows enough
	/// to make them.
	pub(super) fn configuration_actions(&self) -> Vec<Action> {
		return self
			.configuration
			.options()
			.map(|configuration_options| {
				return Action::emit(Update::SessionConfigurationOptions(ConfigurationOptionsUpdate {
					session: self.identifier.clone(),
					configuration_options,
				}));
			})
			.into_iter()
			.collect();
	}

	/// `agent_end` closes one run of the agent, and Pi can start another to
	/// retry. The turn goes on, and the error shows only when Pi gives up.
	fn on_agent_end(&mut self, end: &AgentEnd) -> Vec<Action> {
		if end.will_retry {
			return Vec::new();
		}

		return self
			.last_error
			.take()
			.map(|error| return self.notice(&error))
			.into_iter()
			.collect();
	}

	/// `agent_settled` is where the turn ends: Pi has no retry, compaction or
	/// queued message left to run.
	fn on_settled(&mut self, settled: &AgentSettled) -> Vec<Action> {
		let mut actions: Vec<Action> = self
			.last_error
			.take()
			.map(|error| return self.notice(&error))
			.into_iter()
			.collect();

		let stopped = self.stop_reason(settled);

		self.reset_turn();

		if self.running {
			self.running = false;
			actions.push(Action::EndTurn(Some(stopped)));
		}

		return actions;
	}

	fn stop_reason(&self, settled: &AgentSettled) -> StopReason {
		if settled.aborted {
			return StopReason::Cancelled;
		}

		if self.last_stop.as_deref() == Some(LIMIT_STOP) {
			return StopReason::LimitReached;
		}

		return StopReason::TurnEnded;
	}

	fn on_message_start(&mut self, message: &Message) -> Vec<Action> {
		if message.role == "assistant" {
			self.assistant = Some(assistant_identifier(message));
			self.last_error = None;
			self.last_stop = None;
		}

		return Vec::new();
	}

	fn on_message_update(&mut self, update: MessageUpdate) -> Vec<Action> {
		return match update.assistant_message_event {
			StreamEvent::TextDelta { delta } => self.chunk(ContentBlock::Text(TextContent::new(delta))),
			StreamEvent::ThinkingDelta { delta } => self.chunk(ContentBlock::Thinking(TextContent::new(delta))),
			StreamEvent::ToolcallStart { id, tool_name } => self.on_tool_call_start(id, &tool_name),
			StreamEvent::ToolcallEnd { tool_call } => self.on_tool_call_end(tool_call),
			StreamEvent::Other => Vec::new(),
		};
	}

	fn chunk(&self, content: ContentBlock) -> Vec<Action> {
		let Some(message) = self.assistant.clone() else {
			return Vec::new();
		};

		return vec![Action::emit(Update::SessionMessageChunk(MessageChunk {
			session: self.identifier.clone(),
			message,
			role: MessageRole::Assistant,
			content,
		}))];
	}

	/// The end of an assistant message replaces what the chunks built with the
	/// content that Pi gives as authoritative. The messages of the person, the
	/// results of tools and the rest need no update, because the host has the
	/// prompt and the tool calls carry their results.
	fn on_message_end(&mut self, message: &Message) -> Vec<Action> {
		if message.role != "assistant" {
			return Vec::new();
		}

		let identifier = self.assistant.take().unwrap_or_else(|| return assistant_identifier(message));
		let content = content_blocks(&message.content);

		let mut actions = Vec::new();

		if !content.is_empty() {
			actions.push(Action::emit(Update::SessionMessage(jade_protocol::MessageUpdate {
				session: self.identifier.clone(),
				message: identifier,
				role: MessageRole::Assistant,
				content: Some(content),
			})));
		}

		actions.extend(self.usage_actions(message));

		self.last_stop.clone_from(&message.stop_reason);
		self.last_error = match message.stop_reason.as_deref() {
			Some("error") => message.error.clone(),
			_ => None,
		};

		return actions;
	}

	/// The usage of the session after an assistant message. A message with no
	/// tokens, such as one that failed, says nothing new.
	fn usage_actions(&mut self, message: &Message) -> Vec<Action> {
		let Some(usage) = message.usage.as_ref().filter(|usage| return usage.total_tokens > 0) else {
			return Vec::new();
		};

		self.cost += usage.cost.as_ref().map_or(0.0, |cost| return cost.total);

		let cost = (self.cost > 0.0).then(|| return Cost { amount: self.cost, currency: "USD".to_owned() });

		return vec![Action::emit(Update::SessionUsage(UsageUpdate {
			session: self.identifier.clone(),
			usage: Usage {
				used_tokens: Some(usage.total_tokens),
				context_window: self.configuration.context_window(),
				cost,
			},
		}))];
	}

	fn on_name_changed(&self, name: Option<String>) -> Vec<Action> {
		let Some(title) = name else {
			return Vec::new();
		};

		return vec![Action::emit(Update::SessionDetails(SessionDetailsUpdate {
			session: self.identifier.clone(),
			agent_session: None,
			title: Some(title),
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
		}))];
	}
}

/// Pi gives messages no identifier. Its timestamp in milliseconds names a
/// message of one session, and stays the same when the session resumes.
fn assistant_identifier(message: &Message) -> MessageIdentifier {
	return MessageIdentifier::new(format!("assistant-{}", message.timestamp));
}

/// The text and the thinking of a message. Blocks without text, such as the
/// thinking that a provider keeps hidden, have nothing to show.
fn content_blocks(content: &Content) -> Vec<ContentBlock> {
	return match content {
		Content::Text(text) if !text.is_empty() => vec![ContentBlock::Text(TextContent::new(text.as_str()))],
		Content::Text(_) => Vec::new(),
		Content::Blocks(blocks) => blocks
			.iter()
			.filter_map(|block| {
				return match block {
					Block::Text { text } if !text.is_empty() => {
						Some(ContentBlock::Text(TextContent::new(text.as_str())))
					}
					Block::Thinking { thinking } if !thinking.is_empty() => {
						Some(ContentBlock::Thinking(TextContent::new(thinking.as_str())))
					}
					_ => None,
				};
			})
			.collect(),
	};
}
