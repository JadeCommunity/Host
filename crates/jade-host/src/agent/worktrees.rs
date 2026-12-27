//! The worktrees of a session, from its start on (T-0248).
//!
//! A session that needs worktrees has them made before its agent starts, and a prompt waits
//! for both. That happens under the lock of the start, so whoever comes first makes them:
//! the task that `session/create` leaves behind, or a prompt.
//!
//! What fails stays as it is on the disk, and the next prompt tries again. A command that
//! began can have left a worktree, also when the host was killed. The next try takes that
//! one, and the session and its agent hear that its preparation may not be finished.

use super::record::SessionRecord;
use super::sessions::AgentRuntime;
use super::sessions::Inner;
use super::sessions::Sessions;
use crate::event_log::Detail;
use crate::event_log::yes_or_no;
use crate::plugin::Export;
use crate::plugin::Plugin;
use crate::plugin::PluginHost;
use crate::session_store::RequestFailure;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::StoredProject;
use crate::session_store::StoredWorktree;
use crate::worktree::CommandLimits;
use crate::worktree::Git;
use crate::worktree::Maker;
use crate::worktree::NotMade;
use crate::worktree::Output;
use crate::worktree::Place;
use crate::worktree::Plan;
use crate::worktree::Stop;
use crate::worktree::StopReceiver;
use crate::worktree::StopSender;
use crate::worktree::plan;
use crate::worktree::real_path;
use crate::worktree::stop_channel;
use crate::worktree::worktrees_folder_of;
use jade_protocol::PluginIdentifier;
use jade_protocol::ProjectIdentifier;
use jade_protocol::ProjectListRepositoriesError;
use jade_protocol::ProjectRepositories;
use jade_protocol::Session;
use jade_protocol::SessionError;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionReadWorktreeOutputError;
use jade_protocol::SessionReadWorktreeOutputParameters;
use jade_protocol::SessionWorktree;
use jade_protocol::WorktreeChoice;
use jade_protocol::WorktreeOutput;
use jade_protocol::WorktreeProblem;
use jade_protocol::WorktreeState;
use jade_protocol::method::reason::RepositoriesNotKnown;
use jade_protocol::method::reason::ViewFailed;
use jade_protocol::method::reason::WorktreeNotFound;
use jade_protocol::method::reason::WorktreeNotPossible;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;

/// How long a plugin has for an answer about repositories. It can have to ask a server.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);

/// The command that makes a worktree of a session now, when one runs.
#[derive(Default)]
pub(super) struct Making {
	current: Mutex<Option<Current>>,
}

struct Current {
	/// Nothing once somebody stopped it.
	stop: Option<StopSender>,

	folder: String,
	output: Output,
}

/// The worktrees of a session are made for as long as this lives.
struct MakingGuard<'making> {
	making: &'making Making,
}

/// Where the agent of a new session runs, or nothing for a folder of its own, and the
/// worktrees of the session.
pub(super) struct PlannedFolder {
	pub folder: Option<PathBuf>,
	pub worktrees: Vec<SessionWorktree>,
}

impl Making {
	fn begin(&self) -> (MakingGuard<'_>, StopReceiver) {
		let (stop, receiver) = stop_channel();

		*self.lock() = Some(Current { stop: Some(stop), folder: String::new(), output: Output::default() });

		return (MakingGuard { making: self }, receiver);
	}

	/// Ends the command that runs, and the ones after it do not begin. Returns whether
	/// worktrees were being made.
	pub(super) fn stop(&self, why: Stop) -> bool {
		let Some(stop) = self.lock().as_mut().map(|current| return current.stop.take()) else {
			return false;
		};

		if let Some(stop) = stop {
			let _ = stop.send(why);
		}

		return true;
	}

	/// What the command of the worktree in `folder` printed so far, when it runs now.
	fn output_of(&self, folder: &str) -> Option<WorktreeOutput> {
		return self
			.lock()
			.as_ref()
			.filter(|current| return current.folder == folder)
			.map(|current| return current.output.text());
	}

	fn lock(&self) -> MutexGuard<'_, Option<Current>> {
		// Each change is one assignment, so a panic leaves it usable.
		return self.current.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

impl MakingGuard<'_> {
	/// From now on, `output` is that of the worktree in `folder`.
	fn show(&self, folder: &str, output: &Output) {
		if let Some(current) = self.making.lock().as_mut() {
			folder.clone_into(&mut current.folder);
			current.output = output.clone();
		}
	}
}

impl Drop for MakingGuard<'_> {
	fn drop(&mut self) {
		*self.making.lock() = None;
	}
}

/// The places where worktrees are made now, so that two sessions cannot make the same one,
/// and take each other's for their own.
#[derive(Default)]
pub(super) struct Places {
	taken: Mutex<HashSet<String>>,
}

struct PlaceGuard<'places> {
	places: &'places Places,
	folder: String,
}

impl Places {
	fn take(&self, folder: &str) -> Option<PlaceGuard<'_>> {
		return self
			.lock()
			.insert(folder.to_owned())
			.then(|| return PlaceGuard { places: self, folder: folder.to_owned() });
	}

	fn lock(&self) -> MutexGuard<'_, HashSet<String>> {
		return self.taken.lock().unwrap_or_else(PoisonError::into_inner);
	}
}

impl Drop for PlaceGuard<'_> {
	fn drop(&mut self) {
		self.places.lock().remove(&self.folder);
	}
}

/// What the makers of the worktrees of one session share.
struct Work<'a> {
	record: &'a SessionRecord,
	project: &'a StoredProject,
	git: Git<'a>,
	making: MakingGuard<'a>,
	stop: StopReceiver,
}

impl Sessions {
	/// Makes the worktrees of a new session and starts its agent, after the caller returned.
	pub(super) fn make_and_start(&self, record: &Arc<SessionRecord>) {
		let sessions = self.clone();
		let record = Arc::clone(record);

		tokio::spawn(async move {
			// A host that stops leaves them to the first prompt of the next one.
			let Ok(_start) = sessions.inner.starts.begin() else {
				return;
			};

			let guard = record.starting.lock().await;

			// A prompt can have been faster, and the session can be gone with its project.
			let is_wanted = sessions.inner.record(record.identifier()).is_ok()
				&& sessions.inner.run(record.identifier()).is_none()
				&& !record.is_settled();

			// The person can have settled it meanwhile.
			if is_wanted && sessions.make_worktrees(&record).await && !record.is_settled() {
				sessions.start(&record, None).await;
			}

			drop(guard);
		});
	}

	/// Makes the worktrees that a session lacks. The caller holds the record's `starting`
	/// lock. Returns whether the session has all of them. If not, it shows why.
	pub(super) async fn make_worktrees(&self, record: &SessionRecord) -> bool {
		if record.details().worktrees.iter().all(is_ready) {
			return true;
		}

		let (making, stop) = record.making.begin();

		// A host that stops looks for what is being made after this, so it finds this or this finds out.
		if self.inner.starts.is_closed() {
			return false;
		}

		record.set_error(None);

		let store = &self.inner.storage.store;
		let mut worktrees = match store.worktrees(record.identifier()) {
			Ok(worktrees) => worktrees,
			Err(error) => {
				record.set_error(Some(SessionError::new(format!("the worktrees could not be read: {error}"))));

				return false;
			}
		};

		set_state_of_others(&mut worktrees, &WorktreeState::Making);
		record.set_worktrees(&worktrees);

		let Err((folder, problem, output)) = self.make_each(record, &mut worktrees, making, stop).await else {
			return true;
		};

		record.write_event("worktree-not-made", &[("why", Detail::Word(problem.as_str()))]);

		// The rows still say that they are being made, which is what the next host has to know.
		if matches!(problem, NotMade::HostStopping) {
			return false;
		}

		set_state_of_others(&mut worktrees, &WorktreeState::Failed);

		for worktree in &worktrees {
			// The session says that it is not saved when the next write fails too.
			let _ = store.save_worktree(record.identifier(), worktree);
		}

		record.set_worktrees(&worktrees);
		record.set_error(Some(SessionError {
			message: format!("the worktree {folder} could not be made: {problem}"),
			standard_error: output.last_lines(),
		}));

		return false;
	}

	/// Makes one after the other, until one fails. Then it returns its folder, why, and what
	/// its command printed.
	async fn make_each(
		&self,
		record: &SessionRecord,
		worktrees: &mut [StoredWorktree],
		making: MakingGuard<'_>,
		stop: StopReceiver,
	) -> Result<(), (String, NotMade, Output)> {
		let runtime = self.inner.runtime.wait().await;
		let first = worktrees.first().map_or_default(|first| return first.worktree.folder.clone());

		let project = record
			.details()
			.project
			.and_then(|project| return self.inner.storage.store.project(&project).ok().flatten())
			.ok_or_else(|| return (first.clone(), NotMade::ProjectGone, Output::default()))?;

		let git =
			Git::find(&runtime.environment).ok_or_else(|| return (first, NotMade::GitMissing, Output::default()))?;

		let mut work = Work { record, project: &project, git, making, stop };

		for index in 0..worktrees.len() {
			if is_ready(&worktrees[index].worktree) {
				continue;
			}

			let output = Output::default();

			if let Err(problem) = self.make_one(&mut work, &mut worktrees[index], &output).await {
				return Err((worktrees[index].worktree.folder.clone(), problem, output));
			}

			record.set_worktrees(worktrees);
		}

		return Ok(());
	}

	async fn make_one(&self, work: &mut Work<'_>, stored: &mut StoredWorktree, output: &Output) -> Result<(), NotMade> {
		let folder = stored.worktree.folder.clone();
		let repository = stored.worktree.repository.clone();
		let branch = stored.worktree.branch.clone().unwrap_or_default();
		let _place = self.inner.places.take(&folder).ok_or(NotMade::PlaceTaken)?;
		let options = &self.inner.options;

		let maker = Maker {
			git: &work.git,
			project: &work.project.folder,
			command: work.project.worktrees.create_command.as_deref(),
			repository: Path::new(&repository),
			folder: Path::new(&folder),
			branch: &branch,
			limits: CommandLimits { duration: options.worktree_limit, grace: options.stop_grace },
		};

		match maker.look().await {
			Place::Free => {}
			Place::Worktree { branch } if stored.begun => {
				stored.worktree.branch = branch;
				stored.worktree.incomplete = true;

				return self.finish(work.record, stored);
			}
			Place::Unfinished if stored.begun => return Err(NotMade::Unfinished),
			_ => return Err(NotMade::PlaceTaken),
		}

		stored.begun = true;
		stored.worktree.state = WorktreeState::Making;
		self.save(work.record, stored)?;

		work.making.show(&folder, output);
		work.record.write_event("worktree-begins", &[]);

		let made = maker.make(output.clone(), &mut work.stop).await;

		let _ =
			self.inner
				.storage
				.store
				.save_worktree_output(work.record.identifier(), stored.position, &output.text());

		match made {
			Ok(branch) => stored.worktree.branch = branch,
			Err(problem) => {
				stored.begun = maker.look().await != Place::Free;

				return Err(problem);
			}
		}

		return self.finish(work.record, stored);
	}

	fn finish(&self, record: &SessionRecord, stored: &mut StoredWorktree) -> Result<(), NotMade> {
		stored.worktree.state = WorktreeState::Ready;
		self.save(record, stored)?;
		record.write_event("worktree-ready", &[("incomplete", yes_or_no(stored.worktree.incomplete))]);

		return Ok(());
	}

	fn save(&self, record: &SessionRecord, stored: &StoredWorktree) -> Result<(), NotMade> {
		return match self.inner.storage.store.save_worktree(record.identifier(), stored) {
			Ok(true) => Ok(()),
			Ok(false) => Err(NotMade::NotSaved("the session is not saved".to_owned())),
			Err(error) => Err(NotMade::NotSaved(error.to_string())),
		};
	}

	/// The repositories in which a session of `project` can work, as the first plugin that
	/// knows repositories finds them now, with the sessions that work in their worktrees.
	///
	/// # Errors
	///
	/// Fails when no project has the identifier, when its folder is gone, when no plugin that
	/// is on knows repositories, and when the plugin gives no answer.
	pub async fn list_repositories(
		&self,
		project: &ProjectIdentifier,
	) -> Result<ProjectRepositories, ProjectListRepositoriesError> {
		let runtime = self.inner.runtime.wait().await;
		let folder = self.inner.project_folder::<ProjectListRepositoriesError>(project)?;
		let plugin = knows_repositories(&runtime.plugins).ok_or(RepositoriesNotKnown {})?;

		let mut listed = plugin.list_repositories(&folder, ANSWER_LIMIT).await.map_err(|error| {
			let plugin = PluginIdentifier::new(plugin.manifest().identifier.clone());

			return ViewFailed { plugin, problem: error.to_string() };
		})?;

		for repository in &mut listed.repositories {
			repository.worktrees_folder = worktrees_folder_of(Path::new(&repository.folder))
				.map_or_default(|folder| return folder.to_string_lossy().into_owned());

			for worktree in &mut repository.worktrees {
				worktree.sessions = self.inner.sessions_in(Path::new(&worktree.folder));
			}
		}

		return Ok(listed);
	}

	/// What the command of a worktree of a session printed, so far or at its last run.
	///
	/// # Errors
	///
	/// Fails when no session has the identifier, when it has no worktree in the folder, and
	/// when the database cannot be read.
	pub fn read_worktree_output(
		&self,
		parameters: &SessionReadWorktreeOutputParameters,
	) -> Result<WorktreeOutput, RequestFailure<SessionReadWorktreeOutputError>> {
		let SessionReadWorktreeOutputParameters { session, folder } = parameters;
		let record = self.inner.record(session).map_err(RequestFailure::rejected)?;

		if let Some(output) = record.making.output_of(folder) {
			return Ok(output);
		}

		return self.inner.storage.store.worktree_output(session, folder)?.ok_or_else(|| {
			return RequestFailure::rejected(WorktreeNotFound { session: session.clone(), folder: folder.clone() });
		});
	}
}

impl Inner {
	/// The sessions that work in the worktree in `folder` and are not settled, oldest first.
	fn sessions_in(&self, folder: &Path) -> Vec<SessionIdentifier> {
		let folder = real_path(folder);

		let mut sessions: Vec<Session> = self
			.records()
			.iter()
			.filter(|record| {
				return !record.is_settled()
					&& (real_path(record.folder()).starts_with(&folder)
						|| record
							.details()
							.worktrees
							.iter()
							.any(|worktree| return real_path(Path::new(&worktree.folder)) == folder));
			})
			.map(|record| return record.details())
			.collect();

		sessions.sort_by(|one, other| return one.created_at.cmp(&other.created_at));

		return sessions.into_iter().map(|session| return session.identifier).collect();
	}

	/// What the agent has to know about the worktrees of its session and did not hear yet.
	pub(super) fn worktree_line(&self, record: &SessionRecord) -> Option<String> {
		// Most sessions have none, and need no look into the database.
		if record.details().worktrees.is_empty() {
			return None;
		}

		let untold: Vec<SessionWorktree> = self
			.storage
			.store
			.worktrees(record.identifier())
			.ok()?
			.into_iter()
			.filter(|stored| return !stored.told)
			.map(|stored| return stored.worktree)
			.collect();

		return line_about(&untold, record.folder());
	}

	/// The agent of `record` got the line about its worktrees.
	pub(super) fn note_told(&self, record: &SessionRecord) {
		let store = &self.storage.store;

		for stored in store.worktrees(record.identifier()).unwrap_or_default() {
			// Without the note, the agent hears the same again.
			let _ = store.save_worktree(record.identifier(), &StoredWorktree { told: true, ..stored });
		}
	}
}

/// Checks the worktrees that a client chose for a session of the project in `folder`, and
/// says where its agent runs. Without a choice that is `folder`.
pub(super) async fn plan_worktrees(
	runtime: &AgentRuntime,
	folder: Option<PathBuf>,
	choices: &[WorktreeChoice],
) -> Result<PlannedFolder, WorktreeNotPossible> {
	if choices.is_empty() {
		return Ok(PlannedFolder { folder, worktrees: Vec::new() });
	}

	let refuse = |problem| return WorktreeNotPossible { folder: String::new(), problem };
	let folder = folder.ok_or_else(|| return refuse(WorktreeProblem::NoProject))?;
	let git = Git::find(&runtime.environment).ok_or_else(|| return refuse(WorktreeProblem::GitMissing))?;
	let Plan { folder, worktrees } = plan(&git, &folder, choices).await?;

	return Ok(PlannedFolder { folder: Some(folder), worktrees });
}

/// Marks the worktrees of a session that the host before was making as failed, and returns
/// whether there are some.
pub(super) fn interrupt_worktrees(store: &SessionStore, details: &mut Session) -> Result<bool, StoreError> {
	let mut interrupted = None;

	for worktree in &mut details.worktrees {
		if worktree.state == WorktreeState::Making {
			worktree.state = WorktreeState::Failed;
			interrupted.get_or_insert_with(|| return worktree.folder.clone());
		}
	}

	let Some(folder) = interrupted else {
		return Ok(false);
	};

	for mut stored in store.worktrees(&details.identifier)? {
		if stored.worktree.state == WorktreeState::Making {
			stored.worktree.state = WorktreeState::Failed;
			store.save_worktree(&details.identifier, &stored)?;
		}
	}

	details.error = Some(SessionError::new(format!(
		"the host stopped before the worktree {folder} was made. The next message goes on with it"
	)));

	return Ok(true);
}

/// The first plugin that is on and knows repositories.
fn knows_repositories(plugins: &PluginHost) -> Option<&Plugin> {
	return plugins
		.plugins()
		.find(|plugin| return plugin.is_on() && plugin.manifest().has_export(Export::WorktreeEvents));
}

fn is_ready(worktree: &SessionWorktree) -> bool {
	return worktree.state == WorktreeState::Ready;
}

/// Gives `state` to the worktrees that are not ready.
fn set_state_of_others(worktrees: &mut [StoredWorktree], state: &WorktreeState) {
	for stored in worktrees.iter_mut().filter(|stored| return !is_ready(&stored.worktree)) {
		stored.worktree.state = state.clone();
	}
}

/// What an agent that runs in `folder` has to know about `worktrees`: where those are that
/// it is not in, and which ones may not be prepared. Nothing when it knows all of it by
/// itself.
fn line_about(worktrees: &[SessionWorktree], folder: &Path) -> Option<String> {
	const UNPREPARED: &str = "What prepares it may not have finished, so check it before you rely on it.";

	let (around, beside): (Vec<_>, Vec<_>) = worktrees
		.iter()
		.partition(|worktree| return folder.starts_with(&worktree.folder));

	let mut lines = Vec::with_capacity(beside.len() + 2);

	for worktree in around.into_iter().filter(|worktree| return worktree.incomplete) {
		lines.push(format!("You work in the worktree {}. {UNPREPARED}", worktree.folder));
	}

	if !beside.is_empty() {
		lines.push(
			"This session has a worktree of each repository below. Work on the repository there, and not in its own folder:"
				.to_owned(),
		);
	}

	for SessionWorktree { repository, folder, branch, incomplete, .. } in beside {
		let branch = branch
			.as_ref()
			.map_or_else(String::new, |branch| return format!(", on the branch {branch}"));
		let unprepared = if *incomplete { format!(". {UNPREPARED}") } else { String::new() };

		lines.push(format!("- {repository}: {folder}{branch}{unprepared}"));
	}

	return (!lines.is_empty()).then(|| return format!("Jade says: {}", lines.join("\n")));
}

#[cfg(test)]
mod tests {
	use super::line_about;
	use jade_protocol::SessionWorktree;
	use jade_protocol::WorktreeState;
	use std::path::Path;

	fn worktree(repository: &str, incomplete: bool) -> SessionWorktree {
		return SessionWorktree {
			repository: format!("/work/{repository}"),
			folder: format!("/work/Worktrees/{repository}/fix"),
			branch: Some("fix".to_owned()),
			made_by_jade: true,
			state: WorktreeState::Ready,
			incomplete,
		};
	}

	#[test]
	fn an_agent_hears_only_what_its_folder_does_not_say() {
		let inside = Path::new("/work/Worktrees/host/fix/crates");

		assert_eq!(line_about(&[], inside), None);
		assert_eq!(line_about(&[worktree("host", false)], inside), None);

		assert_eq!(
			line_about(&[worktree("host", true)], inside).as_deref(),
			Some(
				"Jade says: You work in the worktree /work/Worktrees/host/fix. What prepares it may not have \
				finished, so check it before you rely on it."
			)
		);
	}

	#[test]
	fn an_agent_beside_its_worktrees_gets_a_line_for_each() {
		let detached = SessionWorktree { branch: None, ..worktree("nix", false) };
		let worktrees = [worktree("host", false), worktree("plugins", true), detached];

		assert_eq!(
			line_about(&worktrees, Path::new("/work")).as_deref(),
			Some(
				"Jade says: This session has a worktree of each repository below. Work on the repository there, and \
				not in its own folder:\n\
				- /work/host: /work/Worktrees/host/fix, on the branch fix\n\
				- /work/plugins: /work/Worktrees/plugins/fix, on the branch fix. What prepares it may not have \
				finished, so check it before you rely on it.\n\
				- /work/nix: /work/Worktrees/nix/fix"
			)
		);
	}
}
