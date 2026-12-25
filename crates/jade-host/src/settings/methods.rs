use super::profile::ProfileSettings;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::SETTINGS_TOPIC;
use jade_protocol::method::NoError;
use jade_protocol::method::SettingList;
use jade_protocol::method::SettingSet;
use std::sync::Arc;

/// Adds `setting/list`, `setting/set` and the topic `settings` to `router`.
#[must_use]
pub fn add_setting_methods(router: Router, settings: &Arc<ProfileSettings>) -> Router {
	let router = add_method::<SettingList, _, _, _, _>(router, settings, |settings, _| {
		return async move { return Ok::<_, NoError>(settings.list()) };
	});

	let router = add_method::<SettingSet, _, _, _, _>(router, settings, |settings, parameters| {
		return async move { return settings.set(&parameters) };
	});

	return router.topic(SETTINGS_TOPIC, settings.topic().clone());
}
