//! The reports of the sessions that an agent started, which wake it (T-0200).
//!
//! Nothing stores a report. The database has, for each started session, the last
//! turn that its parent asked for and the last one that it was told about. A turn
//! after that one which ended is a report, and its text comes from the transcript
//! when the parent gets it. The parent looks at all that it started when one of
//! them ends a turn, when its own turn ends and when the host starts, so an event
//! that got lost is found the next time.
//!
//! One write adds the reports to the transcript of the parent, starts its turn and
//! moves the mark of each session. So a host that crashes finds a report still to
//! come, or in the transcript of the parent, and never both.

use super::RecordState;
use super::SessionRecord;
use super::Standing;
use super::TurnStart;
use super::queue::order;
use super::reading::last_text_of_turn;
use super::reading::messages;
use crate::agent::identifier::random_identifier;
use crate::agent::letter::ReportLine;
use crate::agent::letter::join;
use crate::session_store::SessionContent;
use jade_protocol::ContentBlock;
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

/// What a started session tells its parent about one turn.
struct Report {
	session: SessionIdentifier,

	/// The turn, by its prompt.
	turn: MessageIdentifier,

	/// When the turn ended, or started when the host did not see its end.
	at: Timestamp,

	text: String,
}

impl SessionRecord {
	/// Whether a turn ended that the parent asked for and did not hear about.
	pub(in crate::agent) fn has_report(&self) -> bool {
		let mut state = self.lock();

		// The marks say it without the transcript, which would have to load.
		return state.report_marks.is_open() && !state.untold_turns().is_empty();
	}

	/// This session does not want to hear about any turn of `started` that it asked
	/// for until now, also not about one that still runs.
	pub(in crate::agent) fn forget_reports_of(&self, started: &Self) {
		let mut state = self.lock();
		let told = started.lock().close_reports();

		state.save_told(started, told);
		drop(state);
	}

	/// The agent of this session stops the turn that runs in `started`, so it does
	/// not want to hear about it. It still does when an earlier turn waits to be told,
	/// because the mark would pass that one too. Returns whether a turn runs.
	pub(in crate::agent) fn forget_running_turn_of(&self, started: &Self) -> bool {
		let mut state = self.lock();
		let mut started_state = started.lock();

		if started_state.cache.details().state != SessionState::Working {
			return false;
		}

		let turns = &started_state.cache.content().extras().turn_times;
		started_state.stopped_by_parent = turns.last().map(|turn| return turn.prompt.clone());

		let is_first = started_state.untold_turns().is_empty();
		let told = is_first.then(|| return started_state.close_reports()).flatten();

		drop(started_state);
		state.save_told(started, told);
		drop(state);

		return true;
	}

	/// The person stops every session that this one started, to have quiet. Their
	/// reports wait until the person goes on with this one, unless a prompt of the
	/// person waits here, which goes before the reports.
	pub(in crate::agent) fn pause_for_reports(&self) {
		let mut state = self.lock();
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

		return state.can_take_reports();
	}

	/// Starts a turn with the reports that wait, and returns it for the agent.
	/// Nothing when none waits, when a turn runs, and when the queue is paused.
	pub(in crate::agent) fn next_reports(&self) -> Option<Vec<PromptContent>> {
		let mut state = self.lock();

		self.find_reports(&mut state);

		if !state.can_take_reports() {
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

		// Held until the marks moved, so that no turn of them starts or ends between the report and its mark.
		let mut states: Vec<_> = reporting.iter().map(|session| return session.lock()).collect();

		let mut reports: Vec<Report> = reporting
			.iter()
			.zip(&mut states)
			.flat_map(|(_, state)| return state.reports())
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
				return MessageSender { session: report.session.clone(), purpose: SenderPurpose::Report };
			})
			.collect();

		let texts: Vec<TextContent> = reports.iter().map(|report| return TextContent::new(&report.text)).collect();

		// Of two turns of a session, the later one is the last in the list, and its mark stays.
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

		for (session, turn) in reported {
			let place = reporting.iter().position(|record| return record.identifier == session);

			if let Some(place) = place {
				states[place].report_marks.reported = Some(turn);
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
		}
	}

	/// Marks every turn that the parent asked for as told. Returns the last one when
	/// that changes the mark.
	fn close_reports(&mut self) -> Option<MessageIdentifier> {
		if !self.report_marks.is_open() {
			return None;
		}

		self.report_marks.reported.clone_from(&self.report_marks.asked);

		return self.report_marks.reported.clone();
	}

	/// Whether the reports that wait can wake the agent: it rests, the person did
	/// not settle the session, and the queue is not paused.
	pub(super) fn can_take_reports(&mut self) -> bool {
		let rests = self.cache.details().state == SessionState::Active;
		let queue = self.cache.content().queue();

		return rests && queue.paused.is_none() && !queue.reports.is_empty();
	}

	/// The turns that the parent asked for, that ended and that it did not hear
	/// about, oldest first.
	fn untold_turns(&mut self) -> Vec<TurnTimes> {
		let Some(parent) = self.cache.details().parent.clone() else {
			return Vec::new();
		};

		let reported = self.report_marks.reported.clone();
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

		let runs = usize::from(content.turn().state != TurnState::Idle);
		let ended = turns.len().saturating_sub(runs);

		return turns
			.get(told..ended)
			.unwrap_or_default()
			.iter()
			.filter(|turn| return is_from(content, &turn.prompt, &parent))
			.cloned()
			.collect();
	}

	/// What the parent gets about each of its [`untold_turns`](Self::untold_turns).
	fn reports(&mut self) -> Vec<Report> {
		let turns = self.untold_turns();
		let details = self.cache.details().clone();
		let reported = self.report_marks.reported.clone();
		let stopped_by_parent = self.stopped_by_parent.clone();
		let content = self.cache.content();
		let person_wrote = has_message_of_person(content, reported.as_ref());
		let cost = content.extras().usage.cost.clone();
		let last = turns.len().saturating_sub(1);

		return turns
			.into_iter()
			.enumerate()
			.map(|(index, turn)| {
				// The error of the session belongs to its last turn.
				let error = details
					.error
					.as_ref()
					.filter(|_| return index == last && turn.stop_reason != Some(StopReason::TurnEnded));

				let written = last_text_of_turn(content, &turn.prompt, MAXIMUM_REPORT_LENGTH);

				let line = ReportLine {
					session: &details,
					turn: &turn,
					cost: cost.as_ref(),
					error: error.map(|error| return error.message.as_str()),
					person_wrote,
					stopped_by_parent: stopped_by_parent.as_ref() == Some(&turn.prompt),
					missing: written.as_ref().map(|(_, missing)| return *missing),
				}
				.to_string();

				let text = match written {
					Some((text, _)) => join(&line, &text),
					None => line,
				};

				return Report {
					session: details.identifier.clone(),
					at: turn.ended_at.unwrap_or(turn.started_at),
					turn: turn.prompt,
					text,
				};
			})
			.collect();
	}
}

/// Whether `sender` wrote the message `message`.
fn is_from(content: &SessionContent, message: &MessageIdentifier, sender: &SessionIdentifier) -> bool {
	return matches!(
		content.entries_from(message).first(),
		Some(TranscriptEntry::Message(message)) if message.senders.iter().any(|known| return known.session == *sender)
	);
}

/// Whether the person wrote to the session after the turn of `after`, or ever.
fn has_message_of_person(content: &SessionContent, after: Option<&MessageIdentifier>) -> bool {
	let entries = after.map_or_else(|| return content.transcript(), |after| return content.entries_from(after));

	return messages(entries).any(|message| return message.role == MessageRole::User && message.senders.is_empty());
}
