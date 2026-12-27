//! What plugins say about the changes of the sessions (T-0242): the topic `views`, with
//! the views and the marks on the sessions, and a topic for the changes of each session
//! that a client looks at.
//!
//! The host decides when to look, and the plugin only answers. It looks for the marks
//! when a turn ended, and once for each session that is not settled when the host starts
//! or the plugin is turned on. For a view it looks while a client follows its topic: when
//! the client comes, when a turn ended, a moment after the agent edited files, and when
//! the person asks.
//!
//! A session that the person deleted or whose project is gone gets a last look without a
//! folder, so that a plugin forgets it (T-0247).
//!
//! There is one look at a time for each topic, and what is known lives in memory alone.

pub use self::methods::add_changes_methods;

use self::schedule::Next;
use self::schedule::Reason;
use self::schedule::Schedule;
use crate::agent::SessionSign;
use crate::agent::Sessions;
use crate::plugin::AskError;
use crate::plugin::DeclaredViewKind;
use crate::plugin::LookRequest;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::session_store::SessionStore;
use crate::socket::DEFAULT_RETENTION;
use crate::socket::Snapshot;
use crate::socket::Topic;
use jade_protocol::ChangeMarks;
use jade_protocol::ChangesAnswer;
use jade_protocol::ChangesParameters;
use jade_protocol::ChangesReadFileError;
use jade_protocol::ChangesReadFileParameters;
use jade_protocol::ChangesReadFileResult;
use jade_protocol::ChangesRefreshError;
use jade_protocol::ChangesSnapshot;
use jade_protocol::Comparison;
use jade_protocol::Icon;
use jade_protocol::PluginIdentifier;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionMarks;
use jade_protocol::SessionState;
use jade_protocol::SvgIcon;
use jade_protocol::Update;
use jade_protocol::View;
use jade_protocol::ViewsSnapshot;
use jade_protocol::method::reason::SessionNotFound;
use jade_protocol::method::reason::ViewFailed;
use jade_protocol::method::reason::ViewNotFound;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::spawn_blocking;
use tokio::time::Instant;

mod methods;
mod schedule;

/// The comparison that the marks are about.
const COMPARISON_OF_MARKS: Comparison = Comparison::MainBranch;

/// How many looks for marks run at once. Those for a view that somebody has open do not
/// wait for them.
const MARKS_AT_ONCE: usize = 2;

/// How long a topic counts as followed without a client, for the one that is about to
/// subscribe.
const ARRIVAL: Duration = Duration::from_secs(10);

/// The most files that a plugin hears an agent edited.
const EDITED_FILES: u32 = 5000;

/// How long things around the changes take. Only tests need others.
#[derive(Debug, Clone, Copy)]
pub struct ChangesOptions {
	/// How long a plugin has for an answer.
	pub answer_limit: Duration,

	/// How long after an edit the host looks, so that many edits are one look.
	pub edit_moment: Duration,

	/// How long after a look the next one comes, unless the person asks.
	pub look_interval: Duration,
}

impl Default for ChangesOptions {
	fn default() -> Self {
		return Self {
			answer_limit: Duration::from_secs(30),
			edit_moment: Duration::from_secs(1),
			look_interval: Duration::from_secs(2),
		};
	}
}

/// The changes of the sessions of a host. Clones share them.
#[derive(Clone)]
pub struct Changes {
	inner: Arc<Inner>,
}

struct Inner {
	plugins: Arc<PluginHost>,
	sessions: Sessions,
	store: Arc<SessionStore>,
	options: ChangesOptions,
	marking: Semaphore,
	state: Mutex<State>,

	/// The topic `views`.
	views: Topic,
}

#[derive(Default)]
struct State {
	watched: HashMap<ChangesParameters, Watched>,
	marks: HashMap<(PluginIdentifier, SessionIdentifier), ChangeMarks>,

	/// The settled sessions, which have no marks.
	settled: HashSet<SessionIdentifier>,
}

/// The changes of a session in one view and with one comparison.
struct Watched {
	topic: Topic,

	/// What the topic says now. Nothing while no client follows it.
	shown: ChangesSnapshot,

	schedule: Arc<Schedule>,

	/// Until when a client can be about to subscribe.
	arrival: Instant,
}

impl Watched {
	fn is_followed(&self) -> bool {
		return self.topic.has_subscribers() || Instant::now() < self.arrival;
	}

	fn show(&mut self, snapshot: ChangesSnapshot) {
		if self.shown == snapshot {
			return;
		}

		self.topic.publish(&Update::ChangesSnapshot(snapshot.clone()));
		self.shown = snapshot;
	}
}

impl Drop for Watched {
	fn drop(&mut self) {
		// Its task ends by itself. A call into the plugin that is cut off would cost the plugin its instance.
		self.schedule.close();
	}
}

impl Changes {
	/// Looks after the changes of `sessions`, with the views of `plugins`. It must be
	/// called inside a Tokio runtime, and once for the sessions of a host.
	#[must_use]
	pub fn new(
		plugins: Arc<PluginHost>,
		sessions: Sessions,
		store: Arc<SessionStore>,
		options: ChangesOptions,
	) -> Self {
		let signs = sessions.follow_signs();

		let inner = Arc::new_cyclic(|inner: &Weak<Inner>| {
			let inner = Weak::clone(inner);

			let views = Topic::with_snapshots(DEFAULT_RETENTION, 0, move || {
				return inner.upgrade().map(|inner| return inner.views_snapshot());
			});

			return Inner {
				plugins,
				sessions,
				store,
				options,
				marking: Semaphore::new(MARKS_AT_ONCE),
				state: Mutex::default(),
				views,
			};
		});

		let changes = Self { inner };

		// What happens meanwhile waits among the signs.
		changes.inner.lock().settled = changes.sessions_in(true);
		changes.look_for_all_marks();
		tokio::spawn(follow(Arc::downgrade(&changes.inner), signs));

		return changes;
	}

	/// The topic `views`.
	pub(crate) fn views_topic(&self) -> Topic {
		return self.inner.views.clone();
	}

	/// The topic of the changes that `parameters` name, for a client that is about to
	/// follow it. Nothing when there is no such session or view.
	pub(crate) fn open(&self, parameters: &ChangesParameters) -> Option<Topic> {
		if matches!(parameters.comparison, Comparison::Unknown(_)) {
			return None;
		}

		self.inner.plugin(&parameters.plugin)?;
		self.inner.sessions.folder(&parameters.session)?;

		let mut state = self.inner.lock();
		let watched = self.watch(&mut state, parameters.clone());

		watched.arrival = Instant::now() + ARRIVAL;
		watched.schedule.ask(Reason::Changed);
		let topic = watched.topic.clone();
		drop(state);

		return Some(topic);
	}

	/// Looks again for the clients that follow the changes.
	///
	/// # Errors
	///
	/// Fails when there is no such session or view.
	pub fn refresh(&self, parameters: &ChangesParameters) -> Result<(), ChangesRefreshError> {
		self.inner.check::<ChangesRefreshError>(parameters)?;

		let state = self.inner.lock();

		if let Some(watched) = state.watched.get(parameters).filter(|watched| return watched.is_followed()) {
			watched.schedule.ask(Reason::Asked);
		}

		drop(state);

		return Ok(());
	}

	/// The change of one file, as the plugin gives it now.
	///
	/// # Errors
	///
	/// Fails when there is no such session or view, and when the plugin gives no answer.
	pub async fn read_file(
		&self,
		parameters: &ChangesReadFileParameters,
	) -> Result<ChangesReadFileResult, ChangesReadFileError> {
		let plugin = self.inner.check::<ChangesReadFileError>(&parameters.changes)?;

		let content = plugin
			.read_changed_file(parameters, self.inner.options.answer_limit)
			.await
			.map_err(|error| {
				let plugin = parameters.changes.plugin.clone();

				return ViewFailed { plugin, problem: error.to_string() };
			})?;

		return Ok(ChangesReadFileResult { content });
	}

	/// Shows the views of `plugin`, which somebody turned on, and looks for its marks.
	pub(crate) fn plugin_on(&self, plugin: &str) {
		if self.inner.plugin(&PluginIdentifier::new(plugin)).is_none() {
			return;
		}

		self.inner.publish_views(&self.inner.lock());
		self.look_for_all_marks();
	}

	/// Forgets what `plugin` said, because somebody turned it off, and takes its views
	/// away. A client that still follows one hears that nothing is known.
	pub(crate) fn plugin_off(&self, plugin: &str) {
		let mut state = self.inner.lock();

		state
			.watched
			.retain(|parameters, watched| return parameters.plugin.as_str() != plugin || watched.is_followed());

		for (parameters, watched) in &mut state.watched {
			if parameters.plugin.as_str() == plugin {
				watched.show(ChangesSnapshot::default());
			}
		}

		state.marks.retain(|(owner, _), _| return owner.as_str() != plugin);
		self.inner.publish_views(&state);
		drop(state);
	}

	/// Looks at each session that is not settled, for its marks and for the clients that
	/// follow it.
	fn look_for_all_marks(&self) {
		let sessions: Vec<SessionIdentifier> = self.sessions_in(false);
		let mut state = self.inner.lock();

		for watched in state.watched.values() {
			watched.schedule.ask(Reason::Changed);
		}

		// The newest one first, because the person sees it first.
		for session in sessions.iter().rev() {
			self.look_for_marks(&mut state, session);
		}

		drop(state);
	}

	/// The sessions of the index that are settled, or those that are not, oldest first.
	fn sessions_in<Sessions>(&self, settled: bool) -> Sessions
	where
		Sessions: FromIterator<SessionIdentifier>,
	{
		return self
			.inner
			.sessions
			.list()
			.sessions
			.into_iter()
			.filter(|session| return (session.state == SessionState::Settled) == settled)
			.map(|session| return session.identifier)
			.collect();
	}

	fn look_for_marks(&self, state: &mut State, session: &SessionIdentifier) {
		for plugin in self.inner.views() {
			self.watch(state, marks_of(plugin, session)).schedule.ask(Reason::Changed);
		}
	}

	/// What the host knows of the changes that `parameters` name. The first call starts the
	/// task that looks after them.
	fn watch<'state>(&self, state: &'state mut State, parameters: ChangesParameters) -> &'state mut Watched {
		return state.watched.entry(parameters.clone()).or_insert_with(|| {
			let ChangesOptions { edit_moment, look_interval, .. } = self.inner.options;
			let schedule = Arc::new(Schedule::new(edit_moment, look_interval));
			let inner = Arc::downgrade(&self.inner);

			let topic = {
				let (inner, parameters) = (Weak::clone(&inner), parameters.clone());

				// Each update has everything, so an older one is of no use.
				Topic::with_snapshots(1, 0, move || return inner.upgrade()?.snapshot(&parameters))
			};

			tokio::spawn(look_after(inner, parameters, Arc::clone(&schedule)));

			return Watched { topic, shown: ChangesSnapshot::default(), schedule, arrival: Instant::now() };
		});
	}

	fn on_sign(&self, session: &SessionIdentifier, sign: SessionSign) {
		// Before the lock, because it reads the session.
		let is_gone = self.inner.sessions.is_gone(session);
		let mut state = self.inner.lock();

		match sign {
			SessionSign::Edited => {
				for watched in state.of(session) {
					if watched.is_followed() {
						watched.schedule.ask(Reason::Edited);
					}
				}
			}
			SessionSign::Rests => {
				state.settled.remove(session);
				state.keep_watched(session, |parameters, watched| {
					return watched.is_followed() || parameters.comparison == COMPARISON_OF_MARKS;
				});

				for watched in state.of(session) {
					watched.schedule.ask(Reason::Changed);
				}

				self.look_for_marks(&mut state, session);
			}
			// It settles once its turn ended.
			SessionSign::Deleted if !is_gone => {}
			SessionSign::Settled | SessionSign::Deleted => {
				state.settled.insert(session.clone());

				// One that only settled can have left changes, which are not of whoever works there next.
				if is_gone {
					self.look_last(&mut state, session);
				}

				state.keep_watched(session, |_, watched| return watched.is_followed());
				self.inner.forget_marks(&mut state, session);
			}
			SessionSign::Removed => {
				state.settled.remove(session);
				self.look_last(&mut state, session);
				state.keep_watched(session, |_, _| return false);
				self.inner.forget_marks(&mut state, session);
			}
		}

		drop(state);
	}

	/// Lets each plugin forget `session`, which is gone. Every task that looks at it says so,
	/// after the look that it can be in the middle of.
	fn look_last(&self, state: &mut State, session: &SessionIdentifier) {
		for plugin in self.inner.views() {
			self.watch(state, marks_of(plugin, session));
		}

		for watched in state.of(session) {
			watched.schedule.ask_last();
		}
	}
}

impl State {
	fn of<'state>(&'state self, session: &'state SessionIdentifier) -> impl Iterator<Item = &'state Watched> {
		return self
			.watched
			.iter()
			.filter(move |(parameters, _)| return parameters.session == *session)
			.map(|(_, watched)| return watched);
	}

	/// Forgets what is known of `session` except what `keeps` says.
	fn keep_watched(&mut self, session: &SessionIdentifier, keeps: impl Fn(&ChangesParameters, &Watched) -> bool) {
		self.watched
			.retain(|parameters, watched| return parameters.session != *session || keeps(parameters, watched));
	}
}

impl Inner {
	/// The plugins that have a view of changes now.
	fn views(&self) -> impl Iterator<Item = &Plugin> {
		return self.plugins.plugins().filter(|plugin| return has_view(plugin));
	}

	/// The plugin with this identifier, when it has a view of changes now.
	fn plugin(&self, plugin: &PluginIdentifier) -> Option<&Plugin> {
		return self.plugins.plugin(plugin.as_str()).filter(|plugin| return has_view(plugin));
	}

	fn check<E>(&self, parameters: &ChangesParameters) -> Result<&Plugin, E>
	where
		E: From<SessionNotFound> + From<ViewNotFound>,
	{
		let ChangesParameters { plugin, session, .. } = parameters;

		if self.sessions.folder(session).is_none() {
			return Err(SessionNotFound { session: session.clone() }.into());
		}

		return self
			.plugin(plugin)
			.ok_or_else(|| return ViewNotFound { plugin: plugin.clone() }.into());
	}

	/// Asks the plugin once, and shows what it says.
	async fn look(&self, parameters: &ChangesParameters, schedule: &Arc<Schedule>) {
		let ChangesParameters { plugin, session, comparison } = parameters;

		let (Some(plugin), Some(folder)) = (self.plugin(plugin), self.sessions.folder(session)) else {
			return;
		};

		let Some(files) = self.is_wanted(parameters) else {
			return;
		};

		// Nobody closes it.
		let _marking = if files { None } else { self.marking.acquire().await.ok() };

		let answer = match self.edited_files(session, &folder).await {
			Ok(edited) => {
				let look = LookRequest { session, folder: &folder, comparison, edited: &edited, files };

				plugin.look(&look, self.options.answer_limit).await
			}
			Err(problem) => Err(AskError::Failed(problem)),
		};

		self.keep(parameters, schedule, files, answer);
	}

	/// Asks the plugin about a session that is gone, with no folder and no files. It has
	/// nothing to answer.
	async fn look_last(&self, ChangesParameters { plugin, session, comparison }: &ChangesParameters) {
		let Some(plugin) = self.plugin(plugin) else {
			return;
		};

		let _marking = self.marking.acquire().await;
		let look = LookRequest { session, folder: Path::new(""), comparison, edited: &[], files: false };

		// The log of the plugin has a call that failed.
		let _ = plugin.look(&look, self.options.answer_limit).await;
	}

	/// Whether somebody needs a look, and then whether they need the files too.
	fn is_wanted(&self, parameters: &ChangesParameters) -> Option<bool> {
		let state = self.lock();
		let files = state.watched.get(parameters)?.is_followed();
		let marks = parameters.comparison == COMPARISON_OF_MARKS && !state.settled.contains(&parameters.session);
		drop(state);

		return (files || marks).then_some(files);
	}

	/// The absolute paths of the files that the agent said it edited.
	async fn edited_files(&self, session: &SessionIdentifier, folder: &Path) -> Result<Vec<String>, String> {
		let store = Arc::clone(&self.store);
		let of_session = session.clone();

		let paths = spawn_blocking(move || return store.edited_paths(&of_session, EDITED_FILES))
			.await
			.map_err(|error| return error.to_string())?
			.map_err(|error| return error.to_string())?;

		return Ok(paths
			.into_iter()
			.map(|path| return folder.join(path).to_string_lossy().into_owned())
			.collect());
	}

	fn keep(
		&self,
		parameters: &ChangesParameters,
		schedule: &Arc<Schedule>,
		files: bool,
		answer: Result<ChangesAnswer, AskError>,
	) {
		let mut state = self.lock();

		// What a plugin said that somebody turned off meanwhile is forgotten already, and so is what it said of a
		// session that is gone.
		if self.plugin(&parameters.plugin).is_none() {
			return;
		}

		let Some(watched) = state
			.watched
			.get_mut(parameters)
			.filter(|watched| return Arc::ptr_eq(&watched.schedule, schedule))
		else {
			return;
		};

		let (marks, repositories, problem) = match answer {
			Ok(ChangesAnswer { marks, repositories }) => (marks, Some(repositories), None),
			// Old numbers would look like new ones, and what the person has open stays with the problem beside it.
			Err(error) => (None, watched.shown.repositories.clone(), Some(error.to_string())),
		};

		if files {
			watched.show(ChangesSnapshot { repositories, problem });
		} else {
			watched.shown = ChangesSnapshot::default();
		}

		if parameters.comparison == COMPARISON_OF_MARKS {
			self.mark(&mut state, parameters, marks);
		}

		drop(state);
	}

	/// Keeps the marks of a session, and tells the clients when they changed.
	fn mark(&self, state: &mut State, parameters: &ChangesParameters, marks: Option<ChangeMarks>) {
		let ChangesParameters { plugin, session, .. } = parameters;
		let marks = marks.filter(|_| return !state.settled.contains(session));
		let key = (plugin.clone(), session.clone());

		let before = match &marks {
			Some(marks) => state.marks.insert(key, marks.clone()),
			None => state.marks.remove(&key),
		};

		if before != marks {
			let marks = SessionMarks { plugin: plugin.clone(), session: session.clone(), marks };

			self.views.publish(&Update::ViewsMarks(marks));
		}
	}

	fn forget_marks(&self, state: &mut State, session: &SessionIdentifier) {
		let plugins: Vec<PluginIdentifier> = state
			.marks
			.keys()
			.filter(|(_, marked)| return marked == session)
			.map(|(plugin, _)| return plugin.clone())
			.collect();

		for plugin in plugins {
			let session = session.clone();

			self.mark(state, &ChangesParameters { plugin, session, comparison: COMPARISON_OF_MARKS }, None);
		}
	}

	fn snapshot(&self, parameters: &ChangesParameters) -> Option<Snapshot> {
		let state = self.lock();
		let watched = state.watched.get(parameters)?;
		let sequence = watched.topic.latest_sequence();
		let shown = watched.shown.clone();
		drop(state);

		return Some(Snapshot { sequence, payload: (&Update::ChangesSnapshot(shown)).into() });
	}

	fn views_snapshot(&self) -> Snapshot {
		let state = self.lock();
		let sequence = self.views.latest_sequence();
		let payload = (&self.describe_views(&state)).into();
		drop(state);

		return Snapshot { sequence, payload };
	}

	fn publish_views(&self, state: &State) {
		self.views.publish(&self.describe_views(state));
	}

	fn describe_views(&self, state: &State) -> Update {
		let views = self
			.views()
			.filter_map(|plugin| {
				let declaration = plugin.manifest().view(DeclaredViewKind::Changes)?;

				return Some(View {
					plugin: identifier_of(plugin),
					kind: declaration.kind.into(),
					name: declaration.name.clone(),
					icon: plugin
						.view_icon(declaration.kind)
						.map(|document| return Icon::Svg(SvgIcon { document: document.to_owned() })),
				});
			})
			.collect();

		let marks = state
			.marks
			.iter()
			.map(|((plugin, session), marks)| {
				return SessionMarks { plugin: plugin.clone(), session: session.clone(), marks: Some(marks.clone()) };
			})
			.collect();

		return Update::ViewsSnapshot(ViewsSnapshot { views, marks });
	}

	fn lock(&self) -> MutexGuard<'_, State> {
		// Each change under the lock replaces values whole, so a panic leaves the state usable.
		return self.state.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

fn has_view(plugin: &Plugin) -> bool {
	return plugin.is_on() && plugin.manifest().view(DeclaredViewKind::Changes).is_some();
}

/// The changes of `session` that its marks come from.
fn marks_of(plugin: &Plugin, session: &SessionIdentifier) -> ChangesParameters {
	return ChangesParameters {
		plugin: identifier_of(plugin),
		session: session.clone(),
		comparison: COMPARISON_OF_MARKS,
	};
}

fn identifier_of(plugin: &Plugin) -> PluginIdentifier {
	return PluginIdentifier::new(&plugin.manifest().identifier);
}

/// Passes on what happens to the sessions, until the host or the changes are gone.
async fn follow(changes: Weak<Inner>, mut signs: UnboundedReceiver<(SessionIdentifier, SessionSign)>) {
	while let Some((session, sign)) = signs.recv().await {
		let Some(inner) = changes.upgrade() else {
			return;
		};

		Changes { inner }.on_sign(&session, sign);
	}
}

/// Looks at the changes that `parameters` name whenever `schedule` says so.
async fn look_after(changes: Weak<Inner>, parameters: ChangesParameters, schedule: Arc<Schedule>) {
	loop {
		let next = schedule.next().await;

		let Some(inner) = changes.upgrade() else {
			return;
		};

		match next {
			Next::Look => inner.look(&parameters, &schedule).await,
			Next::LastLook => inner.look_last(&parameters).await,
			Next::End => return,
		}
	}
}

#[cfg(test)]
mod tests;
