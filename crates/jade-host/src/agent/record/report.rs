//! The reports of the sessions that an agent started, which wake it (T-0200).
//!
//! Nothing stores a report. The database has a row for each piece of work that a
//! parent asked for, with its turns and with what the parent heard of it. Work that
//! ended and that the parent did not hear of is a report, and its text comes from the
//! transcript when the parent gets it. The parent looks at all that it started when
//! something changes under it, when its own turn ends and when the host starts, so an
//! event that got lost is found the next time.
//!
//! A session that started others itself often ends its turn only to wait for them.
//! What it says then is no result. Their reports wake it, and it has finished when
//! it waits for none any more. Its own report then has the last text that it wrote,
//! and how long all of it took.
//!
//! One write adds the reports to the transcript of the parent, starts its turn and
//! says in the row of each piece of work that the parent heard of it. So a host that
//! crashes finds a report still to come, or in the transcript of the parent, and never
//! both.
//!
//! A session that the person deletes leaves no work to report (T-0163). When its parent
//! still waited for something, a row of its own says that it is gone, and goes to the
//! parent the same way.

use super::RecordState;
use super::SessionRecord;
use super::TurnStart;
use super::overview::Sign;
use super::queue::order;
use super::reading::last_text_of_turn;
use super::reading::messages;
use crate::agent::identifier::random_identifier;
use crate::agent::letter::ReportLine;
use crate::agent::letter::Stopper;
use crate::agent::letter::deleted_line;
use crate::agent::letter::join;
use crate::event_log::Detail;
use crate::session_store::Assignment;
use crate::session_store::DeletedSession;
use crate::session_store::SessionContent;
use crate::session_store::Stage;
use crate::session_store::StoreError;
use jade_protocol::ContentBlock;
use jade_protocol::EndedTurn;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageSender;
use jade_protocol::PromptContent;
use jade_protocol::QueuePause;
use jade_protocol::SenderPurpose;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::Timestamp;
use jade_protocol::TurnState;
use jade_protocol::TurnTimes;
use std::sync::Arc;

/// The longest last message of a session that goes into a report, in bytes, which
/// is about 8000 tokens. The median of the run of T-0198 was 4219 characters. The
/// parent can read the rest.
const MAXIMUM_REPORT_LENGTH: usize = 32 * 1024;

/// The most that the reports of one prompt take together, in bytes, so that many
/// at once leave room in the context of the parent. The others follow.
const MAXIMUM_REPORTS_LENGTH: usize = 256 * 1024;

/// What the host knows of the reports of a session beside the work itself, while it
/// runs. Without it a report says less, and none is lost.
#[derive(Debug, Default)]
pub(super) struct ReportNotes {
	/// The turn that somebody stopped, by its prompt, or after which they stopped the
	/// sessions under this one.
	stop: Option<(MessageIdentifier, Stopper)>,

	/// Whether the last turn ended only to wait for other sessions.
	waited: bool,
}

/// Work that the parent asked for, how it ended and how long all of its turns took.
struct EndedWork {
	assignment: Assignment,
	turn: TurnTimes,
}

/// What a started session tells its parent about work that it asked for.
struct Report {
	session: SessionIdentifier,

	/// The work, with what the parent has heard of it once it has the report.
	assignment: Assignment,

	/// How it ended, for a client. The text says the same.
	ended: EndedTurn,

	/// When the last turn ended, or started when the host did not see its end.
	at: Timestamp,

	text: String,
}

impl SessionRecord {
	/// Whether the session ended work that the parent asked for and did not hear about.
	/// One that the person deletes has none, because the parent hears of that alone.
	pub(in crate::agent) fn has_report(&self) -> bool {
		let mut state = self.lock();

		if state.is_deleted() {
			return false;
		}

		// The rows say it without the transcript, which would have to load.
		let has_untold = state.assignments.iter().any(|work| return !work.stage.is_told());

		return has_untold && !self.waits_for_started(&mut state) && !state.ended_work().is_empty();
	}

	/// Reads the sessions that have something to report from the database, unless that
	/// worked before.
	///
	/// # Errors
	///
	/// Fails when one of them cannot be read. Its report would be left out.
	pub(in crate::agent) fn load_reports(&self) -> Result<(), StoreError> {
		for started in self.started() {
			let mut state = started.lock();

			if state.has_open_work() {
				state.cache.load()?;
			}
		}

		return Ok(());
	}

	/// This session does not want to hear about any work of `started` that it asked
	/// for until now, also not about what still runs.
	pub(in crate::agent) fn forget_reports_of(&self, started: &Self) {
		let mut state = self.lock();
		let told = started.lock().close_work();

		state.save_told(started, told);
		drop(state);
	}

	/// The agent of this session stops `started`, so it does not want to hear about
	/// what that does now. It still does when earlier work waits to be told, and
	/// then hears of both. Returns whether something goes on there.
	pub(in crate::agent) fn forget_work_of(&self, started: &Self) -> bool {
		let mut state = self.lock();
		let mut started_state = started.lock();

		let works = started_state.cache.details().state == SessionState::Working;
		let waits = !works && started.waits_for_started(&mut started_state);

		if !works && !waits && !started.has_moving_started() {
			return false;
		}

		started_state.note_stop(Stopper::Parent);

		// What a session waits with is no result yet, so it is not told either.
		let is_first = started_state.ended_work().len() <= usize::from(waits);
		let told = if is_first { started_state.close_work() } else { Vec::new() };

		drop(started_state);
		state.save_told(started, told);
		drop(state);

		return true;
	}

	/// The turn that runs is stopped, or the last one when none does.
	pub(in crate::agent) fn note_stop(&self, stopper: Stopper) {
		self.lock().note_stop(stopper);
	}

	/// Whether somebody stopped the last turn. Its agent can still run for a moment.
	pub(in crate::agent) fn is_stopped(&self) -> bool {
		let state = self.lock();
		let last = state.cache.facts().last_turn.as_ref();

		return last
			.zip(state.report_notes.stop.as_ref())
			.is_some_and(|(last, (turn, _))| return last.prompt == *turn);
	}

	/// Notes whether the turn that ended only waits for other sessions now.
	pub(super) fn note_waiting(&self, state: &mut RecordState) {
		state.report_notes.waited = self.waits_for_started(state);

		if let Some(work) = state.assignments.last().filter(|work| return !work.stage.is_told()) {
			let event = if state.report_notes.waited { "work-waits" } else { "work-ended" };

			state.cache.write_event(event, &[("work", Detail::Turn(&work.first_turn))]);
		}
	}

	/// `stopper` stops every session under this one, or under one above it. The reports
	/// that this one waits for wait until somebody goes on with it, unless a prompt of
	/// the person waits here, which goes before the reports.
	pub(in crate::agent) fn pause_for_reports(&self, stopper: Stopper) {
		let mut state = self.lock();

		if state.cache.details().state != SessionState::Working && self.expects_reports(&state) {
			state.note_stop(stopper);
		}

		let queue = state.cache.content().queue();

		if queue.paused.is_some() || queue.prompts.iter().any(|prompt| return prompt.senders.is_empty()) {
			return;
		}

		self.pause(&mut state, Some(QueuePause::TurnNotFinished));
		drop(state);
	}

	/// Looks at the sessions that this one started, one of which can have a new
	/// report. Returns whether the agent can get the reports now.
	pub(in crate::agent) fn look_for_reports(&self) -> bool {
		let mut state = self.lock();

		self.find_reports(&mut state);

		return self.is_about_to_wake(&mut state);
	}

	/// Starts a turn with the reports that wait, and returns it for the agent.
	/// Nothing when none waits, when a turn runs, and when the queue is paused.
	pub(in crate::agent) fn next_reports(&self) -> Option<Vec<PromptContent>> {
		let mut state = self.lock();

		self.find_reports(&mut state);

		if !self.is_about_to_wake(&mut state) {
			return None;
		}

		let reports = self.take_reports(&mut state);
		drop(state);

		return reports;
	}

	/// The started sessions that have a report for this one, or none when the person
	/// deletes it.
	fn reporting(&self, state: &RecordState) -> Vec<Arc<Self>> {
		if state.is_deleted() {
			return Vec::new();
		}

		let mut started = self.started();
		started.retain(|session| return session.has_report());

		return started;
	}

	/// Whether the agent has to hear something of the sessions that it started.
	fn has_news(&self, state: &RecordState) -> bool {
		return !state.news_of_deleted().is_empty() || !self.reporting(state).is_empty();
	}

	/// Whether a report wakes the agent now: it rests, the person did not settle the
	/// session, the session can be read, and the queue is not paused. When other
	/// sessions woke the agent too often, the queue pauses instead.
	pub(super) fn is_about_to_wake(&self, state: &mut RecordState) -> bool {
		let rests = state.cache.details().state == SessionState::Active;

		if !rests || !self.has_news(state) || state.cache.load().is_err() {
			return false;
		}

		return state.cache.content().queue().paused.is_none() && !self.brake(state);
	}

	/// Makes the queue say which of the started sessions have a report, first those that
	/// the person deleted.
	pub(super) fn find_reports(&self, state: &mut RecordState) {
		let reporting = self.reporting(state);
		let deleted = state.news_of_deleted().iter().map(|deleted| return &deleted.session);

		let reports: Vec<_> = deleted
			.chain(reporting.iter().map(|session| return &session.identifier))
			.cloned()
			.collect();

		let prompts = order(state);
		let paused = state.cache.content().queue().paused.clone();

		self.publish_queue(state, prompts, reports, paused);
	}

	/// Starts a turn with the reports that wait, the oldest first after those of sessions
	/// that the person deleted, and returns it for the agent. Nothing when none does.
	pub(super) fn take_reports(&self, state: &mut RecordState) -> Option<Vec<PromptContent>> {
		let reporting = self.reporting(state);
		let heard = state.news_of_deleted().to_vec();

		if (reporting.is_empty() && heard.is_empty()) || self.brake(state) {
			return None;
		}

		// Held until the rows say it, so that no turn of them starts or ends between the report and its row.
		let mut states: Vec<_> = reporting.iter().map(|session| return session.lock()).collect();

		let mut reports: Vec<Report> = reporting
			.iter()
			.zip(&mut states)
			.flat_map(|(session, state)| return session.reports(state))
			.collect();

		reports.sort_by_key(|report| return report.at);

		let mut length = 0;

		let fitting = reports
			.iter()
			.take_while(|report| {
				let is_first = length == 0;
				length += report.text.len();

				return is_first || length <= MAXIMUM_REPORTS_LENGTH;
			})
			.count();

		reports.truncate(fitting);

		if reports.is_empty() && heard.is_empty() {
			return None;
		}

		let deletions = heard
			.iter()
			.map(|deleted| return MessageSender::new(deleted.session.clone(), SenderPurpose::Report));

		let senders = deletions
			.chain(reports.iter().map(|report| {
				let turn = Some(report.ended.clone());

				return MessageSender { session: report.session.clone(), purpose: SenderPurpose::Report, turn };
			}))
			.collect();

		let texts: Vec<TextContent> = heard
			.iter()
			.map(|deleted| return TextContent::new(deleted_line(deleted)))
			.chain(reports.iter().map(|report| return TextContent::new(&report.text)))
			.collect();

		let told: Vec<_> = reports
			.into_iter()
			.map(|report| return (report.session, report.assignment))
			.collect();

		let start = TurnStart {
			senders,
			told: &told,
			heard: &heard,
			..TurnStart::new(
				MessageIdentifier::new(random_identifier()),
				texts.iter().cloned().map(ContentBlock::Text).collect(),
			)
		};

		self.start_turn(state, start);

		for (session, assignment) in told {
			let place = reporting.iter().position(|record| return record.identifier == session);

			if let Some(place) = place {
				states[place].set_assignment(assignment);
			}
		}

		drop(states);
		self.find_reports(state);

		return Some(texts.into_iter().map(PromptContent::Text).collect());
	}
}

impl RecordState {
	/// Saves with this session what it heard of the work of `started`, as a report
	/// does.
	fn save_told(&mut self, started: &SessionRecord, told: Vec<Assignment>) {
		if told.is_empty() {
			return;
		}

		let told: Vec<_> = told
			.into_iter()
			.map(|assignment| return (started.identifier.clone(), assignment))
			.collect();

		self.cache.save_told(&told);

		// The session above waits for one less, and no update says so.
		started.tell_overviews(Sign::State);
	}

	/// The deleted sessions that the agent has to hear of, or none when the person deletes
	/// this one too.
	fn news_of_deleted(&self) -> &[DeletedSession] {
		return if self.is_deleted() { &[] } else { &self.deleted };
	}

	fn note_stop(&mut self, stopper: Stopper) {
		self.cache.write_event("stopped", &[("by", Detail::Word(stopper.as_str()))]);

		if let Some(turn) = &self.cache.facts().last_turn {
			self.report_notes.stop = Some((turn.prompt.clone(), stopper));
		}
	}

	/// Whether the parent waits for work that it asked for. The session can still be at
	/// it.
	pub(super) fn has_open_work(&self) -> bool {
		return self.assignments.iter().any(|work| return work.stage == Stage::Open);
	}

	/// The work of the parent that a turn with the prompt `turn` belongs to, as its row
	/// has it once the turn starts. Nothing when the parent did not ask for the turn.
	///
	/// Other sessions wake this one for the work that the parent did not hear of. The person goes on with
	/// it when it did not finish, and the parent when it only waited. Whoever goes on
	/// after the parent heard that the work did not finish begins another piece of it,
	/// and the parent hears how that ends, because it asked for it.
	pub(super) fn assign(&self, turn: &MessageIdentifier, senders: &[MessageSender]) -> Option<Assignment> {
		let parent = self.cache.details().parent.as_ref()?;
		let last = self.assignments.last();
		let is_of_parent = senders.iter().any(|sender| return sender.session == *parent);

		if let Some(last) = last.filter(|last| return !last.stage.is_told()) {
			let goes_on = match senders {
				[] => self.cache.facts().last_turn.as_ref().is_some_and(|ended| {
					return ended.prompt == last.last_turn && ended.stop_reason != Some(StopReason::TurnEnded);
				}),
				_ => !is_of_parent || self.report_notes.waited,
			};

			if goes_on {
				return Some(Assignment { last_turn: turn.clone(), ..last.clone() });
			}
		}

		let resumed = !is_of_parent && last.is_some_and(|last| return last.stage == Stage::ToldUnfinished);

		return (is_of_parent || resumed).then(|| return Assignment::new(turn.clone(), resumed));
	}

	/// Keeps `assignment` in the place of what was known of the same work, and of the
	/// work that the parent heard of only the last.
	pub(super) fn set_assignment(&mut self, assignment: Assignment) {
		let known = self
			.assignments
			.iter_mut()
			.find(|known| return known.first_turn == assignment.first_turn);

		match known {
			Some(known) => *known = assignment,
			None => self.assignments.push(assignment),
		}

		let last_heard = self.assignments.iter().rposition(|known| return known.stage.is_told());
		let mut position = 0..;

		self.assignments.retain(|known| {
			let is_last_heard = position.next() == last_heard;

			return !known.stage.is_told() || is_last_heard;
		});
	}

	/// Marks all the work that the parent asked for as told. Returns what that changes.
	fn close_work(&mut self) -> Vec<Assignment> {
		let closed: Vec<_> = self
			.assignments
			.iter()
			.filter(|work| return work.stage != Stage::Told)
			.map(|work| return Assignment { stage: Stage::Told, ..work.clone() })
			.collect();

		for work in &closed {
			self.set_assignment(work.clone());
		}

		return closed;
	}

	/// What the parent asked for and did not hear about, oldest first, as far as no turn
	/// of it runs.
	fn ended_work(&mut self) -> Vec<EndedWork> {
		let content = self.cache.content();
		let turns = &content.extras().turn_times;
		let running = turns.last().filter(|_| return content.turn().state != TurnState::Idle);
		let find = |prompt: &MessageIdentifier| return turns.iter().rfind(|turn| return turn.prompt == *prompt);

		return self
			.assignments
			.iter()
			.filter(|work| {
				return !work.stage.is_told() && running.is_none_or(|running| return running.prompt != work.last_turn);
			})
			.filter_map(|work| {
				let last = find(&work.last_turn)?;
				let started_at = find(&work.first_turn).unwrap_or(last).started_at;

				return Some(EndedWork { assignment: work.clone(), turn: TurnTimes { started_at, ..last.clone() } });
			})
			.collect();
	}
}

impl SessionRecord {
	/// What the parent gets about each piece of work that ended and that it did not hear
	/// about.
	fn reports(&self, state: &mut RecordState) -> Vec<Report> {
		let ended = state.ended_work();
		let waits = self.expects_reports(state);
		let details = state.cache.details().clone();
		let stop = state.report_notes.stop.clone();

		let heard = state
			.assignments
			.iter()
			.rfind(|work| return work.stage.is_told())
			.map(|work| return work.last_turn.clone());

		let content = state.cache.content();
		let pause = content.queue().paused.clone().filter(|_| return waits);
		let person_wrote = has_message_of_person(content, heard.as_ref());
		let cost = content.extras().usage.cost.clone();
		let last = ended.len().saturating_sub(1);

		return ended
			.into_iter()
			.enumerate()
			.map(|(index, EndedWork { assignment, turn })| {
				let is_last = index == last;
				let pause = pause.as_ref().filter(|_| return is_last);
				let is_unfinished = turn.stop_reason != Some(StopReason::TurnEnded) || pause.is_some();

				let stopped_by = stop
					.as_ref()
					.filter(|(stopped, _)| return *stopped == turn.prompt)
					.map(|(_, stopper)| return *stopper);

				// The error of the session belongs to its last turn, or to an agent that did not start for a report after it.
				let error = details.error.as_ref().filter(|_| return is_last && is_unfinished);

				let written = last_text_of_turn(content, &turn.prompt, MAXIMUM_REPORT_LENGTH);

				let line = ReportLine {
					session: &details,
					turn: &turn,
					cost: cost.as_ref(),
					error: error.map(|error| return error.message.as_str()),
					person_wrote,
					resumed: assignment.resumed,
					stopped_by,
					missing: written.as_ref().map(|(_, missing)| return *missing),
					pause,
				}
				.to_string();

				let text = match written {
					Some((text, _)) => join(&line, &text),
					None => line,
				};

				// The parent knows how what it stopped ended, and waits for no other end.
				let is_final = !is_unfinished || matches!(stopped_by, Some(Stopper::Parent | Stopper::Above));

				return Report {
					session: details.identifier.clone(),
					at: turn.ended_at.unwrap_or(turn.started_at),
					ended: EndedTurn {
						started_at: turn.started_at,
						ended_at: turn.ended_at,
						stop_reason: turn.stop_reason,
						cost: cost.clone(),
					},
					assignment: Assignment {
						stage: if is_final { Stage::Told } else { Stage::ToldUnfinished },
						..assignment
					},
					text,
				};
			})
			.collect();
	}
}

/// Whether the person wrote to the session after the turn of `after`, or ever.
fn has_message_of_person(content: &SessionContent, after: Option<&MessageIdentifier>) -> bool {
	let entries = after.map_or_else(
		|| return content.transcript(),
		// The message of the turn itself is no news.
		|after| return content.entries_from(after).get(1..).unwrap_or_default(),
	);

	return messages(entries).any(|message| return message.role == MessageRole::User && message.senders.is_empty());
}
