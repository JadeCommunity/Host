//! Throwaway: a real host whose only agent is the scripted one of `test-plugins`.
//! Arguments: the folder to serve in, the component, the agent's program and its script.

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use jade_host::agent::ListingOptions;
use jade_host::agent::ProjectFolders;
use jade_host::agent::SessionOptions;
use jade_host::agent::Sessions;
use jade_host::agent::add_session_methods;
use jade_host::agent_status::AgentStatuses;
use jade_host::agent_status::add_agent_methods;
use jade_host::configuration::EnvironmentChanges;
use jade_host::environment::CaptureOptions;
use jade_host::environment::HostEnvironment;
use jade_host::plugin::PluginHost;
use jade_host::plugin::PluginLimits;
use jade_host::project::Projects;
use jade_host::project::add_project_methods;
use jade_host::session_store::DATABASE_FILE_NAME;
use jade_host::session_store::SessionStore;
use jade_host::session_store::StoredProject;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::UnixSocketListener;
use jade_host::state::DEFAULT_PROFILE;
use jade_host::state::StateDirectory;
use jade_protocol::ProjectIdentifier;
use jade_protocol::Timestamp;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
	let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
	let [root, component, program, script] = arguments.as_slice() else {
		return Err("usage: scripted_host <folder> <component> <program> <script>".into());
	};

	let plugin = root.join("plugins/scripted");
	fs::create_dir_all(&plugin)?;
	fs::create_dir_all(root.join("project"))?;
	fs::copy(component, plugin.join("plugin.wasm"))?;
	fs::write(
		plugin.join("plugin.toml"),
		format!(
			"identifier = \"scripted\"\nname = \"Scripted\"\nversion = \"0.1.0\"\nhost_api_version = \"0.5.0\"\nexports = [\"driver\"]\ncomponent = \"plugin.wasm\"\n\n[[agents]]\nidentifier = \"scripted\"\nname = \"Scripted agent\"\nprogram = \"{}\"\narguments = [\"--script\", \"{}\"]\n",
			program.display(),
			script.display(),
		),
	)?;

	let environment = HostEnvironment::capture(&CaptureOptions::default(), &EnvironmentChanges::default());
	let plugins = PluginHost::load(&root.join("plugins"), PluginLimits::default(), environment.clone())?;
	let state = StateDirectory::open(root.join("s"))?;
	let store = Arc::new(SessionStore::open(&state.profile(DEFAULT_PROFILE).join(DATABASE_FILE_NAME))?);
	let project = ProjectIdentifier::new("project");

	if store.project(&project)?.is_none() {
		store.insert_project(&StoredProject {
			identifier: project,
			name: "project".to_owned(),
			folder: root.join("project"),
			created_at: Timestamp(1),
		})?;
	}

	let projects = Projects::new(Arc::clone(&store));
	let plugins = Arc::new(plugins);
	let environment = Arc::new(environment);
	let statuses =
		AgentStatuses::detect(Arc::clone(&plugins), Arc::clone(&environment), ListingOptions::new(state.listing()))
			.await;
	let sessions = Sessions::new(
		plugins,
		environment,
		statuses.clone(),
		Arc::clone(&projects) as Arc<dyn ProjectFolders>,
		SessionOptions::default(),
		store,
	)?;
	let listener = UnixSocketListener::bind_in(&state)?;
	let router = add_session_methods(add_agent_methods(Router::new(), &statuses), &sessions);

	println!("serving in {}", root.join("s").display());
	Server::new(add_project_methods(router, &projects, &sessions)).serve(listener).await?;

	return Ok(());
}
