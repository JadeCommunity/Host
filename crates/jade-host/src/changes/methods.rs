use super::Changes;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::CHANGES_TOPIC_PREFIX;
use jade_protocol::Topic;
use jade_protocol::VIEWS_TOPIC;
use jade_protocol::method::ChangesReadFile;
use jade_protocol::method::ChangesRefresh;

/// Adds `changes/refresh`, `changes/read_file`, the topic `views` and the topics of the
/// changes to `router`.
#[must_use]
pub fn add_changes_methods(router: Router, changes: &Changes) -> Router {
	let router = add_method::<ChangesRefresh, _, _, _, _>(router, changes, |changes, parameters| {
		return async move { return changes.refresh(&parameters) };
	});

	let router = add_method::<ChangesReadFile, _, _, _, _>(router, changes, |changes, parameters| {
		return async move { return changes.read_file(&parameters).await };
	});

	let topics = changes.clone();

	return router
		.topic(VIEWS_TOPIC, changes.views_topic())
		.topic_family(CHANGES_TOPIC_PREFIX, move |rest| {
			let Ok(Topic::Changes(parameters)) = format!("{CHANGES_TOPIC_PREFIX}{rest}").parse() else {
				return None;
			};

			return topics.open(&parameters);
		});
}
