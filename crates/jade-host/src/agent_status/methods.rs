use super::statuses::AgentStatuses;
use crate::socket::Router;
use crate::socket::encode;
use jade_protocol::AGENTS_TOPIC;
use jade_protocol::method::AgentList;
use jade_protocol::method::AgentRefresh;
use jade_protocol::method::Method;

/// Adds `agent/list`, `agent/refresh` and the topic `agents` to `router`.
#[must_use]
pub fn add_agent_methods(router: Router, statuses: &AgentStatuses) -> Router {
	let listing = statuses.clone();
	let refreshing = statuses.clone();

	return router
		.query(AgentList::NAME, move |_parameters| {
			let statuses = listing.clone();

			return async move { return encode(&statuses.list()) };
		})
		.query(AgentRefresh::NAME, move |_parameters| {
			let statuses = refreshing.clone();

			return async move { return encode(&statuses.refresh().await) };
		})
		.topic(AGENTS_TOPIC, statuses.topic());
}
