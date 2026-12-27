use super::sessions::Sessions;
use crate::socket::Caller;
use crate::socket::Router;
use crate::socket::add_method;
use crate::socket::add_method_with_caller;
use jade_protocol::Answerer;
use jade_protocol::INDEX_TOPIC;
use jade_protocol::SESSION_TOPIC_PREFIX;
use jade_protocol::STARTED_TOPIC_PREFIX;
use jade_protocol::SessionIdentifier;
use jade_protocol::method::AgentToolIntroduce;
use jade_protocol::method::AgentToolList;
use jade_protocol::method::AgentToolMessage;
use jade_protocol::method::AgentToolRead;
use jade_protocol::method::AgentToolStart;
use jade_protocol::method::AgentToolStop;
use jade_protocol::method::NoError;
use jade_protocol::method::PermissionAnswer;
use jade_protocol::method::QuestionAnswer;
use jade_protocol::method::QueueContinue;
use jade_protocol::method::QueueEdit;
use jade_protocol::method::QueueMove;
use jade_protocol::method::QueueRemove;
use jade_protocol::method::QueueSendNow;
use jade_protocol::method::SessionBringBack;
use jade_protocol::method::SessionCancel;
use jade_protocol::method::SessionCancelStarted;
use jade_protocol::method::SessionClose;
use jade_protocol::method::SessionCreate;
use jade_protocol::method::SessionDelete;
use jade_protocol::method::SessionList;
use jade_protocol::method::SessionOpen;
use jade_protocol::method::SessionPrompt;
use jade_protocol::method::SessionReadImage;
use jade_protocol::method::SessionReadWorktreeOutput;
use jade_protocol::method::SessionSetConfigurationOption;
use jade_protocol::method::SessionSettle;

/// Adds the methods that run sessions to `router`, the topic of each session
/// and the topic of the index.
///
/// The methods are `session/list`, `session/create`, `session/open`,
/// `session/close`, `session/prompt`, `session/read_image`, `session/cancel`,
/// `session/cancel_started`, `session/set_config_option`, `session/settle`,
/// `session/bring_back`, `session/delete`, `queue/edit`, `queue/remove`,
/// `queue/move`, `queue/send_now`, `queue/continue`, `permission/answer` and
/// `question/answer`, and those of the agents, which start with `agent_tool/`.
///
/// The topic of a session is `session/<identifier>`, that of the sessions under it
/// is `started/<identifier>`, and the topic of the index is `index`.
#[must_use]
pub fn add_session_methods(router: Router, sessions: &Sessions) -> Router {
	let topics = sessions.clone();
	let started_topics = sessions.clone();

	let router = add_method::<SessionList, _, _, _, _>(router, sessions, |sessions, _| {
		return async move { return Ok::<_, NoError>(sessions.list()) };
	});

	let router = add_method::<SessionCreate, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.create(&parameters).await };
	});

	let router = add_method::<SessionOpen, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.open(&parameters.session) };
	});

	let router = add_method::<SessionClose, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.close(&parameters.session).await };
	});

	let router = add_method::<SessionPrompt, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.prompt(&parameters.session, parameters.prompt).await };
	});

	let router = add_agent_tool_methods(add_queue_methods(router, sessions), sessions);

	let router = add_method::<SessionReadImage, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.read_image(&parameters) };
	});

	let router = add_method::<SessionReadWorktreeOutput, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.read_worktree_output(&parameters) };
	});

	let router = add_method::<SessionCancel, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.cancel(&parameters.session).await };
	});

	let router = add_method::<SessionCancelStarted, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.cancel_started(&parameters.session).await };
	});

	let router = add_method::<SessionSetConfigurationOption, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.set_configuration_option(parameters).await };
	});

	let router = add_method::<SessionSettle, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.settle(&parameters.session) };
	});

	let router = add_method::<SessionBringBack, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.bring_back(&parameters.session) };
	});

	let router = add_method::<SessionDelete, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.delete(&parameters.session) };
	});

	let router =
		add_method_with_caller::<PermissionAnswer, _, _, _, _>(router, sessions, |sessions, parameters, caller| {
			return async move { return sessions.answer_permission(parameters, answerer(&caller)).await };
		});

	let router =
		add_method_with_caller::<QuestionAnswer, _, _, _, _>(router, sessions, |sessions, parameters, caller| {
			return async move { return sessions.answer_question(parameters, answerer(&caller)).await };
		});

	return router
		.topic(INDEX_TOPIC, sessions.index_topic())
		.topic_family(SESSION_TOPIC_PREFIX, move |identifier| {
			return topics.topic(&SessionIdentifier::new(identifier));
		})
		.topic_family(STARTED_TOPIC_PREFIX, move |identifier| {
			return started_topics.started_topic(&SessionIdentifier::new(identifier));
		});
}

/// Adds the methods of the queues of the sessions (T-0021).
fn add_queue_methods(router: Router, sessions: &Sessions) -> Router {
	let router = add_method::<QueueEdit, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.edit_queued_prompt(&parameters) };
	});

	let router = add_method::<QueueRemove, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.remove_queued_prompt(&parameters) };
	});

	let router = add_method::<QueueMove, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.move_queued_prompt(&parameters) };
	});

	let router = add_method::<QueueSendNow, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.send_now(&parameters).await };
	});

	return add_method::<QueueContinue, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.continue_queue(&parameters.session).await };
	});
}

/// Adds the methods that `jade mcp` calls for the agent of a session (T-0200).
fn add_agent_tool_methods(router: Router, sessions: &Sessions) -> Router {
	let router = add_method::<AgentToolIntroduce, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.introduce(&parameters) };
	});

	let router = add_method::<AgentToolStart, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.start_session(parameters).await };
	});

	let router = add_method::<AgentToolMessage, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.write_message(parameters).await };
	});

	let router = add_method::<AgentToolList, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.list_started(&parameters) };
	});

	let router = add_method::<AgentToolRead, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.read_started(&parameters) };
	});

	return add_method::<AgentToolStop, _, _, _, _>(router, sessions, |sessions, parameters| {
		return async move { return sessions.stop_started(&parameters).await };
	});
}

/// The client that answers an ask, by the name it gave (D-0097).
fn answerer(caller: &Caller) -> Answerer {
	return Answerer { name: caller.name().map(str::to_owned) };
}
