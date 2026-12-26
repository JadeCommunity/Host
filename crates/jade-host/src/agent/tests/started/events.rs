//! What the log of the events says afterwards.

use super::support::ToolHost;
use super::support::working_script;
use crate::event_log::EVENT_LOG_FILE_NAME;
use jade_protocol::SessionIdentifier;
use std::fs;

impl ToolHost {
	/// The lines of the log without their times, once one of them has `last`.
	pub(super) async fn events_until(&self, last: &str) -> Vec<String> {
		let path = self.fixture.logs().join(EVENT_LOG_FILE_NAME);
		let read = || return fs::read_to_string(&path).unwrap_or_default();

		self.wait_until(last, |_| return read().contains(last)).await;

		return read()
			.lines()
			.filter_map(|line| return Some(line.split_once(' ')?.1.to_owned()))
			.collect();
	}
}

/// The events of `session`, without what names another one or a turn.
fn events_of(lines: &[String], session: &SessionIdentifier) -> Vec<String> {
	let session = format!("session={session}");

	return lines
		.iter()
		.filter(|line| return line.contains(&session))
		.map(|line| {
			return line
				.split(' ')
				.filter(|word| {
					return !["session=", "turn=", "work=", "from="]
						.iter()
						.any(|name| return word.starts_with(name));
				})
				.collect::<Vec<_>>()
				.join(" ");
		})
		.collect();
}

#[tokio::test]
async fn the_log_says_how_work_was_asked_for_done_and_told_and_no_text_of_it() {
	let mut host = ToolHost::new(&working_script()).await;
	let parent = host.parent.clone();
	let started = host.start("Secret title").await;

	host.finish(&started).await;
	host.until_reported(1).await;
	host.finish(&parent).await;
	host.call("session/cancel", &parent).await;
	host.call("session/close", &parent).await;

	let lines = host.events_until("agent-ended").await;

	assert_eq!(
		events_of(&lines, &started),
		[
			"agent-starts resumes=no",
			"agent-started",
			"turn-started by=brief",
			"work-asked resumed=no",
			"turn-ended reason=turnEnded",
			"work-ended",
		]
	);

	assert_eq!(
		events_of(&lines, &parent),
		[
			"agent-starts resumes=no",
			"agent-started",
			"wake",
			"turn-started by=report",
			"work-told stage=told",
			"turn-ended reason=turnEnded",
			"stopped by=person",
			"agent-ends why=requested",
			"agent-ended code=-1",
		]
	);

	let text = lines.join("\n");
	let folder = host.fixture.folder("first").display().to_string();

	for private in ["Secret", "title", "Do ", "the answer", "agent-1", &folder] {
		assert!(!text.contains(private), "{private} in {text}");
	}

	assert!(lines[0].starts_with("host-started sessions=0"), "{lines:?}");
}
