//! Permission requests and questions through a host: the scenarios "Answer", "Question", "Answered elsewhere", "Reopen
//! with a pending request" and "Several sessions".

use jade_client::Client;
use jade_client::ClientConfiguration;
use jade_protocol::ChoiceAnswer;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::QuestionAnswer;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::SessionIdentifier;
use jade_protocol::method::PermissionAnswer;
use jade_protocol::method::PermissionAnswerParameters;
use tempfile::TempDir;
use tokio::time::timeout;

use super::support::Answered;
use super::support::Host;
use super::support::Window;
use super::support::connected;
use crate::host::CLIENT_NAME;
use crate::host::tests::support::PATIENCE;
use crate::host::tests::support::TestResult;
use crate::host::tests::support::configuration;
use crate::shell::Answer;
use crate::shell::fixtures;

/// The recorded permission request of Claude Code.
const REQUEST: &str = "00000000-0000-4000-8000-000000000023";

const CARD: &str = "permission/00000000-0000-4000-8000-000000000023";
const ALLOW: &str = "permission/00000000-0000-4000-8000-000000000023/allow";
const NOTE: &str = "permission/00000000-0000-4000-8000-000000000023/answered";

/// The mark of the row of the recorded session, which waits for the person.
const MARK: &str = "session/session-1/waiting";

/// The scenario "Answer": the person allows a request of Claude Code, the host gets it, and the card and the mark of
/// the row go.
#[tokio::test]
async fn controller_answers_a_permission_request_and_the_request_closes() -> TestResult {
	let directory = TempDir::new()?;
	let host = Host::recorded()?;
	let waiting = fixtures::permission_request();
	let session = waiting.details.identifier.clone();

	host.add_session(waiting)?;

	let _serving = host.serve(directory.path())?;
	let mut window = Window::open(connected(), directory.path());

	window
		.until("the mark of the session that waits", |runtime| return runtime.find(MARK).is_some())
		.await?;

	window.press("session/session-1");
	window
		.until("the card of the request", |runtime| return runtime.find(CARD).is_some())
		.await?;

	window.press(ALLOW);
	window
		.until("the request closed", |runtime| return runtime.find(CARD).is_none())
		.await?;

	window
		.until("the row without its mark", |runtime| return runtime.find(MARK).is_none())
		.await?;

	assert!(window.runtime.find(NOTE).is_none(), "the answer of the window has a note that another client answered");

	let allowed = Answer::Permission {
		request: PermissionRequestIdentifier::new(REQUEST),
		option: PermissionOptionIdentifier::new("allow"),
	};

	assert_eq!(host.answers(), [Answered { session, answer: allowed, by: Some(CLIENT_NAME.to_owned()) }]);

	return Ok(());
}

/// The scenario "Question": Pi asks which of three colours, the person picks the second, and the host gets it.
#[tokio::test]
async fn controller_answers_a_question_with_the_option_picked_and_the_question_closes() -> TestResult {
	let directory = TempDir::new()?;
	let host = Host::recorded()?;
	let waiting = fixtures::pi_dialog(0);
	let session = waiting.details.identifier.clone();
	let question = waiting.questions[0].identifier.clone();
	let card = ["question/", question.as_str()].concat();
	let green = [card.as_str(), "/option/1"].concat();

	host.add_session(waiting)?;

	let _serving = host.serve(directory.path())?;
	let mut window = Window::open(connected(), directory.path());

	window
		.until("the mark of the session that waits", |runtime| return runtime.find(MARK).is_some())
		.await?;

	window.press("session/session-1");
	window
		.until("the card of the question", |runtime| return runtime.find(&card).is_some())
		.await?;

	window.press(&green);
	window
		.until("the question closed", |runtime| return runtime.find(&card).is_none())
		.await?;

	let picked = QuestionAnswer::Choice(ChoiceAnswer { options: vec![QuestionOptionIdentifier::new("1")], text: None });

	assert_eq!(
		host.answers(),
		[Answered { session, answer: Answer::Question { question, answer: picked }, by: Some(CLIENT_NAME.to_owned()) }]
	);

	return Ok(());
}

/// The scenario "Answered elsewhere": a second client, named Phone, allows the request that the window shows, and the
/// window closes the request with a note that Phone answered.
#[tokio::test]
async fn controller_says_which_client_answered_elsewhere() -> TestResult {
	let directory = TempDir::new()?;
	let host = Host::recorded()?;
	let waiting = fixtures::permission_request();
	let session = waiting.details.identifier.clone();

	host.add_session(waiting)?;

	let _serving = host.serve(directory.path())?;
	let mut window = Window::open(connected(), directory.path());

	window
		.until("the mark of the session that waits", |runtime| return runtime.find(MARK).is_some())
		.await?;

	window.press("session/session-1");
	window
		.until("the card of the request", |runtime| return runtime.find(CARD).is_some())
		.await?;

	let phone =
		Client::start(ClientConfiguration { name: Some("Phone".to_owned()), ..configuration(directory.path()) });
	let parameters = PermissionAnswerParameters {
		session,
		request: PermissionRequestIdentifier::new(REQUEST),
		option: PermissionOptionIdentifier::new("allow"),
	};

	timeout(PATIENCE, phone.request::<PermissionAnswer>(&parameters)).await??;

	window
		.until("the request closed", |runtime| return runtime.find(CARD).is_none())
		.await?;

	window
		.until("the note that Phone answered", |runtime| {
			return runtime.accessibility_json().to_string().contains("Phone answered: Allow");
		})
		.await?;

	return Ok(());
}

/// The scenario "Reopen with a pending request": the request came while no window was open, so the first window marks
/// the session in the sidebar and shows the request once the person opens it.
#[tokio::test]
async fn controller_shows_a_request_that_came_while_the_window_was_closed() -> TestResult {
	let directory = TempDir::new()?;
	let host = Host::recorded()?;

	host.add_session(fixtures::permission_request())?;

	let _serving = host.serve(directory.path())?;
	let mut window = Window::open(connected(), directory.path());

	window
		.until("the mark of the session that waits", |runtime| return runtime.find(MARK).is_some())
		.await?;

	assert!(window.runtime.state.open_session().is_none(), "a session opened by itself");

	window.press("session/session-1");
	window
		.until("the card of the request", |runtime| return runtime.find(CARD).is_some())
		.await?;

	assert!(window.runtime.find(ALLOW).is_some());

	return Ok(());
}

/// The scenario "Several sessions": two sessions wait, the person answers the request of one, and the other keeps its
/// mark.
#[tokio::test]
async fn controller_keeps_the_mark_of_the_other_session_that_waits() -> TestResult {
	let directory = TempDir::new()?;
	let host = Host::recorded()?;
	let mut other = fixtures::permission_request();

	other.details.identifier = SessionIdentifier::new("session-2");
	other.details.title = Some("Second session".to_owned());
	other.permission_requests[0].identifier = PermissionRequestIdentifier::new("request-2");

	host.add_session(fixtures::permission_request())?;
	host.add_session(other)?;

	let _serving = host.serve(directory.path())?;
	let mut window = Window::open(connected(), directory.path());
	let other_mark = "session/session-2/waiting";

	window
		.until("the marks of both sessions", |runtime| {
			return runtime.find(MARK).is_some() && runtime.find(other_mark).is_some();
		})
		.await?;

	window.press("session/session-1");
	window
		.until("the card of the request", |runtime| return runtime.find(CARD).is_some())
		.await?;

	window.press(ALLOW);
	window
		.until("the row of the answered session without its mark", |runtime| return runtime.find(MARK).is_none())
		.await?;

	assert!(window.runtime.find(other_mark).is_some(), "the other session lost its mark");

	return Ok(());
}
