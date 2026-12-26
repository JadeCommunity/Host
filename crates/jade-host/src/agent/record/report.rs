//! The reports of the sessions that an agent started, which wake it (T-0200).
//!
//! Nothing stores a report. The database has, for each started session, the last
//! turn that its parent asked for and the last one that it was told about. A turn
//! after that one is a report once the session finished it, and its text comes from
//! the transcript when the parent gets it. The parent looks at all that it started
//! when something changes under it, when its own turn ends and when the host starts,
//! so an event that got lost is found the next time.
//!
//! A session that started others itself often ends its turn only to wait for them.
//! What it says then is no result. Their reports wake it, and it has finished when
//! it waits for none any more. Its own report then has the last text that it wrote,
//! and how long all of it took.
//!
//! One write adds the reports to the transcript of the parent, starts its turn and
//! moves the mark of each session. So a host that crashes finds a report still to
//! come, or in the transcript of the parent, and never both.

use super::RecordState;
use super::SessionRecord;
use super::Standing;
use super::TurnStart;
use super::overview::Sign;
use super::queue::order;
use super::reading::last_text_of_turn;
use super::reading::messages;
use crate::agent::identifier::random_identifier;
use crate::agent::letter::ReportLine;
use crate::agent::letter::Stopper;
use crate::agent::letter::Writer;
use crate::agent::letter::join;
use crate::session_store::SessionContent;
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
use jade_protocol::TranscriptEntry;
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

/// What the host knows of the reports of a session beside their marks, while it
/// runs. Without it a report says less, and none is lost.
#[derive(Debug, Default)]
pub(super) struct ReportNotes {
	/// The turn that somebody stopped, by its prompt, or after which they stopped the
	/// sessions under this one.
	stop: Option<(MessageIdentifier, Stopper)>,

	/// The turns that ended only to wait for other sessions.
	waited: Vec<MessageIdentifier>,

	/// Whether the parent heard last that the session did not finish what it asked for,
	/// and did not stop it itself.
	pub told_unfinished: bool,

	/// The turn with which the person went on after that, by its prompt.
	pub resumed: Option<MessageIdentifier>,
}

/// What the parent asked for in one turn, or in several of which the first ones only
/// waited, and how it ended.
struct AskedTurn {
	first: TurnTimes,

	/// The last turn of it. Other sessions woke this one after the first, or the person
	/// went on with it after it was stopped.
	last: TurnTimes,

	/// The last turn that the parent asked for, by its prompt, which is the mark.
	asked: MessageIdentifier,
}

/// What a started session tells its parent about one turn that it asked for.
struct Report {
	session: SessionIdentifier,

	/// The turn, by its prompt.
	turn: MessageIdentifier,

	/// How it ended, for a client. The text says the same.
	ended: EndedTurn,

	/// Whether the session did not finish, and the parent did not stop it.
	is_unfinished: bool,

	/// When the turn ended, or started when the host did not see its end.
	at: Timestamp,

	text: String,
}

impl SessionRecord {
	/// Whether the session finished a turn that the parent asked for and did not hear
	/// about.
	pub(in crate::agent) fn has_report(&self) -> bool {
		let mut state = self.lock();

		// The marks say it without the transcript, which would have to load.
		return state.report_marks.is_open() && !self.waits_for_started(&mut state) && !state.untold_turns().is_empty();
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

			if state.report_marks.is_open() {
				state.cache.load()?;
			}
		}

		return Ok(());
	}

	/// This session does not want to hear about any turn of `started` that it asked
	/// for until now, also not about one that still runs.
	pub(in crate::agent) fn forget_reports_of(&self, started: &Self) {
		let mut state = self.lock();
		let told = started.lock().close_reports();

		state.save_told(started, told);
		drop(state);
	}

	/// The agent of this session stops `started`, so it does not want to hear about
	/// what that does now. It still does when an earlier turn waits to be told, because
	/// the mark would pass that one too. Returns whether something goes on there.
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
		let is_first = started_state.untold_turns().len() <= usize::from(waits);
		let told = is_first.then(|| return started_state.close_reports()).flatten();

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

	/// Notes a turn that ended only to wait for other sessions.
	pub(super) fn note_waiting(&self, state: &mut RecordState) {
		if self.waits_for_started(state)
			&& let Some(turn) = state.cache.facts().last_turn.clone()
		{
			state.report_notes.waited.push(turn.prompt);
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
	/// deleted it.
	fn reporting(&self, state: &RecordState) -> Vec<Arc<Self>> {
		if state.standing == Standing::Deleted {
			return Vec::new();
		}

		let mut started = self.started();
		started.retain(|session| return session.has_report());

		return started;
	}

	/// Whether a report wakes the agent now: it rests, the person did not settle the
	/// session, the session can be read, and the queue is not paused. When other
	/// sessions woke the agent too often, the queue pauses instead.
	pub(super) fn is_about_to_wake(&self, state: &mut RecordState) -> bool {
		let rests = state.cache.details().state == SessionState::Active;

		if !rests || self.reporting(state).is_empty() || state.cache.load().is_err() {
			return false;
		}

		return state.cache.content().queue().paused.is_none() && !self.brake(state);
	}

	/// Makes the queue say which of the started sessions have a report.
	pub(super) fn find_reports(&self, state: &mut RecordState) {
		let reports: Vec<_> = self
			.reporting(state)
			.iter()
			.map(|session| return session.identifier.clone())
			.collect();

		let prompts = order(state);
		let paused = state.cache.content().queue().paused.clone();

		self.publish_queue(state, prompts, reports, paused);
	}

	/// Starts a turn with the reports that wait, the oldest first, and returns it
	/// for the agent. Nothing when none does.
	pub(super) fn take_reports(&self, state: &mut RecordState) -> Option<Vec<PromptContent>> {
		let reporting = self.reporting(state);

		if reporting.is_empty() || self.brake(state) {
			return None;
		}

		// Held until the marks moved, so that no turn of them starts or ends between the report and its mark.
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

		if reports.is_empty() {
			return None;
		}

		let senders = reports
			.iter()
			.map(|report| {
				let turn = Some(report.ended.clone());

				return MessageSender { session: report.session.clone(), purpose: SenderPurpose::Report, turn };
			})
			.collect();

		let texts: Vec<TextContent> = reports.iter().map(|report| return TextContent::new(&report.text)).collect();

		// Of two turns of a session, the later one is the last in the list, and its mark stays.
		let unfinished: Vec<bool> = reports.iter().map(|report| return report.is_unfinished).collect();
		let reported: Vec<_> = reports.into_iter().map(|report| return (report.session, report.turn)).collect();

		let start = TurnStart {
			senders,
			reported: &reported,
			..TurnStart::new(
				MessageIdentifier::new(random_identifier()),
				texts.iter().cloned().map(ContentBlock::Text).collect(),
			)
		};

		self.start_turn(state, start);

		for ((session, turn), is_unfinished) in reported.into_iter().zip(unfinished) {
			let place = reporting.iter().position(|record| return record.identifier == session);

			if let Some(place) = place {
				let state = &mut states[place];

				state.report_marks.reported = Some(turn);
				state.report_notes.told_unfinished = is_unfinished;
				state.report_notes.waited.clear();
			}
		}

		drop(states);
		self.find_reports(state);

		return Some(texts.into_iter().map(PromptContent::Text).collect());
	}
}

impl RecordState {
	/// Saves the mark of `started` with the session that started it, as a report
	/// does. So all of them go through one cache, and one that a failed write kept
	/// never comes after a newer one.
	fn save_told(&mut self, started: &SessionRecord, turn: Option<MessageIdentifier>) {
		if let Some(turn) = turn {
			self.cache.save_reported(started.identifier.clone(), turn);
			// The session above waits for one less, and no update says so.
			started.tell_overviews(Sign::State);
		}
	}

	fn note_stop(&mut self, stopper: Stopper) {
		if let Some(turn) = &self.cache.facts().last_turn {
			self.report_notes.stop = Some((turn.prompt.clone(), stopper));
		}
	}

	/// Marks every turn that the parent asked for as told. Returns the last one when
	/// that changes the mark.
	fn close_reports(&mut self) -> Option<MessageIdentifier> {
		self.report_notes.told_unfinished = false;
		self.report_notes.waited.clear();

		if !self.report_marks.is_open() {
			return None;
		}

		self.report_marks.reported.clone_from(&self.report_marks.asked);

		return self.report_marks.reported.clone();
	}

	/// What the parent asked for and did not hear about, oldest first, as far as it
	/// ended.
	///
	/// Each starts with a turn that the parent asked for, and goes on with those in
	/// which other sessions woke this one. When it did not finish, the next turn of the
	/// person goes on with it, and when it only waited, so does the next one that the
	/// parent asks for.
	fn untold_turns(&mut self) -> Vec<AskedTurn> {
		let Some(parent) = self.cache.details().parent.clone() else {
			return Vec::new();
		};

		let reported = self.report_marks.reported.clone();
		let newest_asked = self.report_marks.asked.clone();
		let waited = self.report_notes.waited.clone();
		let content = self.cache.content();
		let turns = &content.extras().turn_times;

		// The parent heard of a turn that is missing here when the write of that turn failed before a crash. What is left
		// is older.
		let told = reported.map_or(0, |reported| {
			return turns
				.iter()
				.rposition(|turn| return turn.prompt == reported)
				.map_or(turns.len(), |position| return position + 1);
		});

		let mut asked: Vec<AskedTurn> = Vec::new();

		for turn in turns.get(told..).unwrap_or_default() {
			let writer = writer_of(content, &turn.prompt, &parent);
			let is_asked = writer == Some(Writer::Parent) || newest_asked.as_ref() == Some(&turn.prompt);

			let before = asked.last_mut().filter(|before| {
				return match writer {
					Some(Writer::Started) => true,
					Some(Writer::Parent) => waited.contains(&before.last.prompt),
					None => before.last.stop_reason != Some(StopReason::TurnEnded),
				};
			});

			match before {
				Some(before) => {
					before.last = turn.clone();

					if is_asked {
						before.asked = turn.prompt.clone();
					}
				}
				None if is_asked => {
					asked.push(AskedTurn { first: turn.clone(), last: turn.clone(), asked: turn.prompt.clone() });
				}
				None => {}
			}
		}

		let running = turns.last().filter(|_| return content.turn().state != TurnState::Idle);

		if asked
			.last()
			.zip(running)
			.is_some_and(|(asked, running)| return asked.last.prompt == running.prompt)
		{
			asked.pop();
		}

		return asked;
	}
}

impl SessionRecord {
	/// What the parent gets about each turn that it asked for and did not hear about.
	fn reports(&self, state: &mut RecordState) -> Vec<Report> {
		let turns = state.untold_turns();
		let waits = self.expects_reports(state);
		let details = state.cache.details().clone();
		let reported = state.report_marks.reported.clone();
		let stop = state.report_notes.stop.clone();
		let resumed = state.report_notes.resumed.clone();
		let content = state.cache.content();
		let pause = content.queue().paused.clone().filter(|_| return waits);
		let person_wrote = has_message_of_person(content, reported.as_ref());
		let cost = content.extras().usage.cost.clone();
		let last = turns.len().saturating_sub(1);

		return turns
			.into_iter()
			.enumerate()
			.map(|(index, AskedTurn { first, last: end, asked })| {
				let is_last = index == last;
				let turn = TurnTimes { started_at: first.started_at, ..end };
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
					resumed: resumed.as_ref() == Some(&first.prompt),
					stopped_by,
					missing: written.as_ref().map(|(_, missing)| return *missing),
					pause,
				}
				.to_string();

				let text = match written {
					Some((text, _)) => join(&line, &text),
					None => line,
				};

				return Report {
					session: details.identifier.clone(),
					at: turn.ended_at.unwrap_or(turn.started_at),
					ended: EndedTurn {
						started_at: turn.started_at,
						ended_at: turn.ended_at,
						stop_reason: turn.stop_reason,
						cost: cost.clone(),
					},
					turn: asked,
					is_unfinished: is_unfinished && !matches!(stopped_by, Some(Stopper::Parent | Stopper::Above)),
					text,
				};
			})
			.collect();
	}
}

/// Which session wrote the message `message`: `parent`, or one that this one
/// started. Nothing for one of the person.
fn writer_of(content: &SessionContent, message: &MessageIdentifier, parent: &SessionIdentifier) -> Option<Writer> {
	let Some(TranscriptEntry::Message(message)) = content.entries_from(message).first() else {
		return None;
	};

	if message.senders.is_empty() {
		return None;
	}

	let is_from_parent = message.senders.iter().any(|sender| return sender.session == *parent);

	return Some(if is_from_parent { Writer::Parent } else { Writer::Started });
}

/// Whether the person wrote to the session after the turn of `after`, or ever.
fn has_message_of_person(content: &SessionContent, after: Option<&MessageIdentifier>) -> bool {
	let entries = after.map_or_else(|| return content.transcript(), |after| return content.entries_from(after));

	return messages(entries).any(|message| return message.role == MessageRole::User && message.senders.is_empty());
}
