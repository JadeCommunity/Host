use super::FileSearch;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::method::ProjectSearchFiles;
use jade_protocol::method::SessionSearchFiles;

/// Adds `session/search_files` and `project/search_files` to `router`.
#[must_use]
pub fn add_file_methods(router: Router, files: &FileSearch) -> Router {
	let router = add_method::<SessionSearchFiles, _, _, _, _>(router, files, |files, parameters| {
		return async move { return files.search_session(&parameters).await };
	});

	return add_method::<ProjectSearchFiles, _, _, _, _>(router, files, |files, parameters| {
		return async move { return files.search_project(&parameters).await };
	});
}
