use super::projects::Projects;
use crate::agent::Sessions;
use crate::session_store::RequestFailure;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::PROJECTS_TOPIC;
use jade_protocol::Project;
use jade_protocol::ProjectRemoveError;
use jade_protocol::ProjectRemoveParameters;
use jade_protocol::method::NoError;
use jade_protocol::method::ProjectAdd;
use jade_protocol::method::ProjectList;
use jade_protocol::method::ProjectListRepositories;
use jade_protocol::method::ProjectRemove;
use jade_protocol::method::ProjectRename;
use jade_protocol::method::ProjectSetMark;
use jade_protocol::method::ProjectSetWorktrees;
use std::sync::Arc;

/// What the methods of the projects share.
#[derive(Clone)]
struct Context {
	projects: Arc<Projects>,
	sessions: Sessions,
}

/// Adds the methods of the projects to `router`, and the topic `projects`.
///
/// The methods are `project/list`, `project/add`, `project/rename`,
/// `project/set_mark`, `project/set_worktrees`, `project/list_repositories` and `project/remove`. Removing a
/// project also removes its sessions from the index and from the host's cache, which is
/// why the methods need `sessions`.
#[must_use]
pub fn add_project_methods(router: Router, projects: &Arc<Projects>, sessions: &Sessions) -> Router {
	let context = Context { projects: Arc::clone(projects), sessions: sessions.clone() };

	let router = add_method::<ProjectList, _, _, _, _>(router, &context, |context, _| {
		return async move { return context.projects.list().map_err(RequestFailure::<NoError>::from) };
	});

	let router = add_method::<ProjectAdd, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return context.projects.add(&parameters) };
	});

	let router = add_method::<ProjectRename, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return context.projects.rename(&parameters.project, &parameters.name) };
	});

	let router = add_method::<ProjectSetMark, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return context.projects.set_mark(&parameters) };
	});

	let router = add_method::<ProjectSetWorktrees, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return context.projects.set_worktrees(&parameters) };
	});

	let router = add_method::<ProjectListRepositories, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return context.sessions.list_repositories(&parameters.project).await };
	});

	let router = add_method::<ProjectRemove, _, _, _, _>(router, &context, |context, parameters| {
		return async move { return remove(&context, &parameters).await };
	});

	return router.topic(PROJECTS_TOPIC, projects.topic().clone());
}

async fn remove(
	context: &Context,
	parameters: &ProjectRemoveParameters,
) -> Result<(), RequestFailure<ProjectRemoveError>> {
	let project: Project = context.projects.get::<ProjectRemoveError>(&parameters.project)?;

	context.sessions.remove_project_sessions(&project.identifier).await?;

	return context.projects.remove(&project.identifier);
}
