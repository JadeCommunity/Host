use super::detection::describe;
use super::detection::detect_agent;
use super::detection::show_off;
use crate::agent::ListingOptions;
use crate::agent::listing::ListingError;
use crate::agent::listing::list_models;
use crate::environment::HostEnvironment;
use crate::plugin::AgentDeclaration;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Payload;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::Agent;
use jade_protocol::AgentIdentifier;
use jade_protocol::AgentListResult;
use jade_protocol::AgentModel;
use jade_protocol::AgentOffer;
use jade_protocol::AgentState;
use jade_protocol::AgentsSnapshot;
use jade_protocol::Update;
use jade_protocol::method::reason::AgentNotReady;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use tokio::sync::oneshot;

/// The agents that the plugins of a host declare, with their status.
///
/// Detecting runs when the host starts and when a client asks for a refresh
/// (D-0043). After each detection, the host runs every installed agent once,
/// in the background, to list its models (T-0078) and its modes (T-0152), and
/// an agent keeps the ones it had until the new list comes. Between those, the list changes
/// only when a session teaches the host that an agent needs a sign-in (see
/// [`sign_in_required`]). A change reaches the subscribers of the topic
/// `agents` as an `agents/agent` update,
/// and a subscription that gives no sequence number starts with a snapshot
/// (D-0083). The sequence numbers live in memory, so they start again with the
/// host (D-0081).
///
/// Clones share the list.
///
/// [`sign_in_required`]: Self::sign_in_required
#[derive(Clone)]
pub struct AgentStatuses {
	inner: Arc<Inner>,
}

struct Inner {
	plugins: Arc<PluginHost>,
	environment: Arc<HostEnvironment>,
	listing: ListingOptions,
	state: Mutex<State>,
	topic: Topic,

	/// Held while the host detects, so that two detections do not store their
	/// results in the wrong order.
	detecting: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
	agents: Vec<Agent>,

	/// The hints of the agents that a session said need a sign-in, since the
	/// last refresh.
	taught: BTreeMap<AgentIdentifier, String>,

	/// The last listing that started for each agent.
	listings: BTreeMap<AgentIdentifier, Listing>,
}

impl State {
	/// The agent with this identifier, when the list has it.
	fn agent(&self, agent: &AgentIdentifier) -> Option<&Agent> {
		return self.agents.iter().find(|known| return known.identifier == *agent);
	}
}

/// A listing of the models of an agent.
struct Listing {
	/// Held by the listing that talks with the driver of the agent.
	turn: Arc<tokio::sync::Mutex<()>>,

	/// Ends the listing when it is dropped, which happens when another one takes
	/// its place and when its plugin goes off.
	running: Option<oneshot::Sender<()>>,
}

impl AgentStatuses {
	/// The agents that `plugins` declare, with no status yet: the list is empty
	/// until the first [`refresh`](Self::refresh). `environment` gives the
	/// PATH that the host searches (D-0043), and `listing` where and for how
	/// long the agents run to list their models.
	#[must_use]
	pub fn new(plugins: Arc<PluginHost>, environment: Arc<HostEnvironment>, listing: ListingOptions) -> Self {
		let inner = Arc::new_cyclic(|inner: &Weak<Inner>| {
			let inner = inner.clone();

			let topic = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return inner.upgrade().map(|inner| return inner.snapshot());
			});

			return Inner {
				plugins,
				environment,
				listing,
				state: Mutex::new(State::default()),
				topic,
				detecting: tokio::sync::Mutex::new(()),
			};
		});

		return Self { inner };
	}

	/// Detects every agent that `plugins` declare, as [`new`](Self::new) and
	/// [`refresh`](Self::refresh) do together.
	///
	/// Detection runs each plugin's code, so it takes as long as the plugins'
	/// `--version` runs do, each under the limits of the plugin (D-0034). The
	/// listings of the models go on after it returns.
	pub async fn detect(plugins: Arc<PluginHost>, environment: Arc<HostEnvironment>, listing: ListingOptions) -> Self {
		let statuses = Self::new(plugins, environment, listing);
		statuses.refresh().await;

		return statuses;
	}

	/// The agents, and the sequence number of the topic `agents` that they
	/// reflect.
	#[must_use]
	pub fn list(&self) -> AgentListResult {
		return self.inner.list();
	}

	/// The topic `agents`, which starts with a snapshot of the agents.
	#[must_use]
	pub fn topic(&self) -> Topic {
		return self.inner.topic.clone();
	}

	/// Detects every agent again, for example after the person installed one,
	/// and returns the new list. What sessions taught the host is forgotten:
	/// an agent that needs a sign-in shows so again only when its plugin's
	/// detection says it, or when another session finds out.
	///
	/// The models and the modes of each installed agent are listed again in the
	/// background, and reach the topic when they come. The list that this
	/// returns has the ones that the agents had.
	pub async fn refresh(&self) -> AgentListResult {
		let _detecting = self.inner.detecting.lock().await;

		self.inner.lock().taught.clear();

		let detected = self.inner.detect(|_, _| return true).await;
		let list = self.inner.store(detected);

		self.list_models(&list.agents);

		return list;
	}

	/// Detects the agents of `plugin` again, which somebody turned on, and lists their
	/// models in the background.
	pub(crate) async fn refresh_plugin(&self, plugin: &str) {
		let _detecting = self.inner.detecting.lock().await;

		let detected = self.inner.detect(|declaring, _| return is_plugin(declaring, plugin)).await;
		let list = self.inner.store(detected);

		self.list_models(list.agents.iter().filter(|agent| return agent.plugin.as_str() == plugin));
	}

	/// Shows the agents of `plugin`, which somebody turned off, as that, and ends the
	/// listings of their models. A detection that runs changes nothing of it.
	pub(crate) fn plugin_off(&self, plugin: &str) {
		let of_plugin = self
			.inner
			.plugins
			.agents()
			.filter(|(declaring, _)| return is_plugin(declaring, plugin));

		let agents: Vec<Agent> = of_plugin
			.map(|(plugin, declaration)| return describe(plugin, declaration))
			.collect();

		let mut state = self.inner.lock();

		for agent in &agents {
			state.taught.remove(&agent.identifier);

			if let Some(listing) = state.listings.get_mut(&agent.identifier) {
				listing.running = None;
			}
		}

		drop(state);

		self.inner.store(agents);
	}

	/// The models that `agent` offers, as the host last listed them. Empty for
	/// an agent that the list does not have, or whose models did not come.
	#[must_use]
	pub fn models(&self, agent: &AgentIdentifier) -> Vec<AgentModel> {
		return self
			.inner
			.lock()
			.agent(agent)
			.map_or_default(|known| return known.models.clone());
	}

	/// Whether `agent` offers the permission mode `mode`, as the host last
	/// listed its modes.
	#[must_use]
	pub fn offers_mode(&self, agent: &AgentIdentifier, mode: &str) -> bool {
		return self
			.inner
			.lock()
			.agent(agent)
			.is_some_and(|known| return known.modes.iter().any(|offered| return offered.value == mode));
	}

	/// A session of `agent` showed that it needs the person to sign in. The
	/// agent shows so, with `hint`, until the next refresh.
	pub fn sign_in_required(&self, agent: &AgentIdentifier, hint: &str) {
		let mut state = self.inner.lock();

		state.taught.insert(agent.clone(), hint.to_owned());

		let Some(known) = state.agents.iter_mut().find(|known| return known.identifier == *agent) else {
			return;
		};

		if !teach(known, hint) {
			return;
		}

		self.inner.topic.publish(&Update::Agent(known.clone()));
		drop(state);
	}

	/// Checks that the plugin of `agent` supports its installed version
	/// (D-0080). The plugin gave the status when the host last detected, so an
	/// agent that the list shows as unsupported is detected again first: the
	/// person may have updated it since, and a session is refused only if it is
	/// still unsupported.
	///
	/// An agent that is unknown to the list passes, and so does one that needs a
	/// sign-in, because the person signs in with the agent and the session shows
	/// whether it worked.
	///
	/// # Errors
	///
	/// Returns the state and the plugin's hint when the version is not supported.
	pub async fn check_supported(&self, agent: &AgentIdentifier) -> Result<(), AgentNotReady> {
		let shown_as_unsupported = self
			.inner
			.lock()
			.agent(agent)
			.is_some_and(|known| return known.state == AgentState::VersionUnsupported);

		if !shown_as_unsupported {
			return Ok(());
		}

		let _detecting = self.inner.detecting.lock().await;

		let detected = self
			.inner
			.detect(|_, declaration| return declaration.identifier == agent.as_str())
			.await;
		let stored = self.inner.store(detected);

		self.list_models(stored.agents.iter().filter(|known| return known.identifier == *agent));

		let unsupported = stored
			.agents
			.into_iter()
			.find(|known| return known.identifier == *agent && known.state == AgentState::VersionUnsupported);

		return match unsupported {
			Some(known) => Err(AgentNotReady { agent: known.identifier, state: known.state, hint: known.hint }),
			None => Ok(()),
		};
	}

	/// Starts a listing of the models of each installed agent of `agents`, in
	/// the background. Each one replaces the listing of its agent that runs.
	fn list_models<'a>(&self, agents: impl IntoIterator<Item = &'a Agent>) {
		let installed = agents.into_iter().filter(|agent| return agent.state == AgentState::Installed);

		for agent in installed {
			let identifier = agent.identifier.clone();
			let plugin = agent.plugin.clone();
			let (turn, replaced) = self.inner.start_listing(&identifier);

			let inner = Arc::downgrade(&self.inner);
			let plugins = Arc::clone(&self.inner.plugins);
			let environment = Arc::clone(&self.inner.environment);
			let options = self.inner.listing.clone();

			tokio::spawn(async move {
				let Some(plugin) = plugins.plugin(plugin.as_str()) else {
					return;
				};

				let offer = list_models(plugin, identifier.as_str(), &environment, &options, &turn, replaced).await;

				if matches!(offer, Err(ListingError::Replaced)) {
					return;
				}

				// A listing that fails leaves the agent with no models and no
				// modes: a session then starts on the agent's own defaults.
				let offer = offer.unwrap_or_default();

				if let Some(inner) = inner.upgrade() {
					inner.store_offer(&identifier, offer);
				}
			});
		}
	}
}

impl Inner {
	/// Detects the agents that `chosen` takes, in the order the plugins declare
	/// them.
	async fn detect(&self, chosen: impl Fn(&Plugin, &AgentDeclaration) -> bool) -> Vec<Agent> {
		let mut detected = Vec::new();

		for (plugin, declaration) in self.plugins.agents() {
			if chosen(plugin, declaration) {
				detected.push(detect_agent(plugin, declaration, &self.environment).await);
			}
		}

		return detected;
	}

	/// Puts `detected` into the list, with what sessions taught the host on
	/// top, and tells the subscribers of each agent that changed. An agent that
	/// the list does not have yet is added at the end. An agent that is still
	/// installed keeps the models and the modes it had, and any other has none. One
	/// whose plugin went off since the detection looked at it shows as that.
	fn store(&self, detected: Vec<Agent>) -> AgentListResult {
		let mut state = self.lock();

		for mut agent in detected {
			let plugin = self.plugins.plugin(agent.plugin.as_str());

			if plugin.is_some_and(|plugin| return !plugin.is_on()) {
				show_off(&mut agent);
			}

			if let Some(hint) = state.taught.get(&agent.identifier) {
				teach(&mut agent, hint);
			}

			let known = state
				.agents
				.iter_mut()
				.find(|known| return known.identifier == agent.identifier);

			if let Some(known) = &known
				&& agent.state == AgentState::Installed
			{
				agent.models.clone_from(&known.models);
				agent.modes.clone_from(&known.modes);
				agent.default_mode.clone_from(&known.default_mode);
			}

			match known {
				Some(known) if *known == agent => continue,
				Some(known) => known.clone_from(&agent),
				None => state.agents.push(agent.clone()),
			}

			self.topic.publish(&Update::Agent(agent));
		}

		let list = AgentListResult { agents: state.agents.clone(), sequence: self.topic.latest_sequence() };
		drop(state);

		return list;
	}

	/// Starts a listing of `agent`, which replaces the one that runs. Returns the
	/// turn that it has to take before it talks with the driver, and what
	/// resolves when another listing replaces it.
	fn start_listing(&self, agent: &AgentIdentifier) -> (Arc<tokio::sync::Mutex<()>>, oneshot::Receiver<()>) {
		let (sender, replaced) = oneshot::channel();
		let mut state = self.lock();

		let turn = state.listings.remove(agent).map_or_else(Arc::default, |last| return last.turn);

		state
			.listings
			.insert(agent.clone(), Listing { turn: Arc::clone(&turn), running: Some(sender) });
		drop(state);

		return (turn, replaced);
	}

	/// Stores what a listing of `agent` gave, and tells the subscribers when it
	/// changed. The offer of an agent that is no longer installed changes
	/// nothing.
	fn store_offer(&self, agent: &AgentIdentifier, offer: AgentOffer) {
		let mut state = self.lock();

		let Some(known) = state.agents.iter_mut().find(|known| return known.identifier == *agent) else {
			return;
		};

		let AgentOffer { models, modes, default_mode } = offer;
		let unchanged = known.models == models && known.modes == modes && known.default_mode == default_mode;

		if known.state != AgentState::Installed || unchanged {
			return;
		}

		known.models = models;
		known.modes = modes;
		known.default_mode = default_mode;

		self.topic.publish(&Update::Agent(known.clone()));
		drop(state);
	}

	fn list(&self) -> AgentListResult {
		let state = self.lock();
		let list = AgentListResult { agents: state.agents.clone(), sequence: self.topic.latest_sequence() };
		drop(state);

		return list;
	}

	fn snapshot(&self) -> Snapshot {
		let AgentListResult { agents, sequence } = self.list();

		return Snapshot { sequence, payload: Payload::from(&Update::AgentsSnapshot(AgentsSnapshot { agents })) };
	}

	fn lock(&self) -> MutexGuard<'_, State> {
		// Each change under the lock is one assignment or push, followed by a
		// publication, so a panic leaves the list usable.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

fn is_plugin(plugin: &Plugin, identifier: &str) -> bool {
	return plugin.manifest().identifier == identifier;
}

/// Shows `agent` as needing a sign-in with `hint`, when it is installed. An
/// agent that is missing or unsupported has a more urgent state. Returns
/// whether the agent changed.
fn teach(agent: &mut Agent, hint: &str) -> bool {
	let installed = matches!(agent.state, AgentState::Installed | AgentState::SignInRequired);

	if !installed || (agent.state == AgentState::SignInRequired && agent.hint.as_deref() == Some(hint)) {
		return false;
	}

	agent.state = AgentState::SignInRequired;
	agent.hint = Some(hint.to_owned());

	return true;
}
