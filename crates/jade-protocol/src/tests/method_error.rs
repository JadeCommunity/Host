//! The errors of the methods, through a JSON-RPC error object.

use super::TestResult;
use super::samples;
use crate::AgentIdentifier;
use crate::AgentState;
use crate::ChangesReadFileError;
use crate::ChangesRefreshError;
use crate::ConfigurationOptionIdentifier;
use crate::ErrorObject;
use crate::HostSessions;
use crate::HostStopError;
use crate::ImageIdentifier;
use crate::ImageMediaType;
use crate::MessageIdentifier;
use crate::NoCommonVersion;
use crate::PermissionAnswerError;
use crate::PermissionOptionIdentifier;
use crate::PermissionRequestIdentifier;
use crate::PermissionRequestStatus;
use crate::PluginIdentifier;
use crate::PluginSwitchError;
use crate::ProjectAddError;
use crate::ProjectIdentifier;
use crate::ProjectRemoveError;
use crate::ProjectRenameError;
use crate::ProjectSearchFilesError;
use crate::ProjectSetMarkError;
use crate::ProjectSetWorktreesError;
use crate::ProtocolVersion;
use crate::QuestionAnswerError;
use crate::QuestionIdentifier;
use crate::QuestionStatus;
use crate::QueueContinueError;
use crate::QueueEditError;
use crate::QueueMoveError;
use crate::QueueRemoveError;
use crate::QueueSendNowError;
use crate::SessionBringBackError;
use crate::SessionCancelError;
use crate::SessionCancelStartedError;
use crate::SessionCloseError;
use crate::SessionCreateError;
use crate::SessionDeleteError;
use crate::SessionOpenError;
use crate::SessionPromptError;
use crate::SessionReadImageError;
use crate::SessionReadWorktreeOutputError;
use crate::SessionSearchFilesError;
use crate::SessionSetConfigurationOptionError;
use crate::SessionSettleError;
use crate::SettingSetError;
use crate::SubscribeError;
use crate::VersionRange;
use crate::WorktreeProblem;
use crate::error_code;
use crate::method::MethodError;
use crate::method::reason;
use serde_json::json;
use std::fmt::Debug;

/// Puts each error in an error object, checks its code and its reason, and
/// reads it back.
pub fn assert_errors_round_trip<E>(errors: Vec<(E, i64, &str)>) -> TestResult
where
	E: MethodError + PartialEq + Debug,
{
	for (error, code, reason) in errors {
		let object = error.to_error_object()?;

		assert_eq!(object.code, code, "{error:?}");
		assert_eq!(object.message, error.to_string());
		assert_eq!(object.data.as_ref().and_then(|data| data.get("reason")), Some(&json!(reason)));
		assert_eq!(E::from_error_object(&object), Some(error));
	}

	return Ok(());
}

fn session_not_found() -> reason::SessionNotFound {
	return reason::SessionNotFound { session: samples::session_identifier() };
}

fn session_not_open() -> reason::SessionNotOpen {
	return reason::SessionNotOpen { session: samples::session_identifier() };
}

fn project_not_found() -> reason::ProjectNotFound {
	return reason::ProjectNotFound { project: ProjectIdentifier::new("p1") };
}

fn folder_missing() -> reason::ProjectFolderMissing {
	return reason::ProjectFolderMissing { project: ProjectIdentifier::new("p1"), folder: "/gone".to_owned() };
}

fn not_ready() -> reason::AgentNotReady {
	return reason::AgentNotReady { agent: AgentIdentifier::new("pi"), state: AgentState::SignInRequired, hint: None };
}

fn model_not_offered() -> reason::ModelNotOffered {
	return reason::ModelNotOffered {
		agent: AgentIdentifier::new("pi"),
		model: "example/large".to_owned(),
		effort: Some("max".to_owned()),
	};
}

fn mode_not_offered() -> reason::ModeNotOffered {
	return reason::ModeNotOffered { agent: AgentIdentifier::new("pi"), mode: "plan".to_owned() };
}

fn configuration_option() -> ConfigurationOptionIdentifier {
	return ConfigurationOptionIdentifier::new("model");
}

fn permission_request() -> PermissionRequestIdentifier {
	return PermissionRequestIdentifier::new("request-0");
}

fn question() -> QuestionIdentifier {
	return QuestionIdentifier::new("question-0");
}

#[test]
fn every_error_of_the_methods_of_the_host_comes_back_the_same() -> TestResult {
	let sessions = HostSessions { working: 2, waiting_for_person: 1, starting: 0 };

	return assert_errors_round_trip(vec![(
		HostStopError::from(reason::SessionsWorking { sessions }),
		error_code::SESSIONS_WORKING,
		"sessionsWorking",
	)]);
}

#[test]
fn the_work_of_the_sessions_reads_as_a_sentence() {
	let cases = [
		(HostSessions::default(), "no session works"),
		(HostSessions { working: 1, ..HostSessions::default() }, "1 session works"),
		(
			HostSessions { working: 2, waiting_for_person: 1, starting: 0 },
			"2 sessions work, 1 session waits for the person",
		),
		(
			HostSessions { waiting_for_person: 2, starting: 1, working: 0 },
			"2 sessions wait for the person, 1 session starts",
		),
	];

	for (sessions, text) in cases {
		assert_eq!(sessions.to_string(), text);
	}
}

#[test]
fn every_error_of_the_project_methods_comes_back_the_same() -> TestResult {
	let folder_not_found = reason::FolderNotFound { folder: "/nowhere".to_owned() };

	assert_errors_round_trip(vec![
		(ProjectAddError::from(folder_not_found), error_code::FOLDER_NOT_FOUND, "folderNotFound"),
		(ProjectAddError::from(reason::NameEmpty {}), error_code::NAME_EMPTY, "nameEmpty"),
	])?;

	assert_errors_round_trip(vec![
		(ProjectRenameError::from(project_not_found()), error_code::PROJECT_NOT_FOUND, "projectNotFound"),
		(ProjectRenameError::from(reason::NameEmpty {}), error_code::NAME_EMPTY, "nameEmpty"),
	])?;

	assert_errors_round_trip(vec![
		(ProjectSetMarkError::from(project_not_found()), error_code::PROJECT_NOT_FOUND, "projectNotFound"),
		(ProjectSetMarkError::from(reason::MarkNameInvalid {}), error_code::MARK_NAME_INVALID, "markNameInvalid"),
	])?;

	assert_errors_round_trip(vec![
		(ProjectSetWorktreesError::from(project_not_found()), error_code::PROJECT_NOT_FOUND, "projectNotFound"),
		(ProjectSetWorktreesError::from(reason::CommandInvalid {}), error_code::COMMAND_INVALID, "commandInvalid"),
	])?;

	assert_errors_round_trip(vec![(
		ProjectRemoveError::from(project_not_found()),
		error_code::PROJECT_NOT_FOUND,
		"projectNotFound",
	)])?;

	return Ok(());
}

#[test]
fn every_error_of_the_methods_that_start_and_end_sessions_comes_back_the_same() -> TestResult {
	let agent_not_found = reason::AgentNotFound { agent: AgentIdentifier::new("pi") };

	let worktree_not_possible =
		reason::WorktreeNotPossible { folder: "/work/jade".to_owned(), problem: WorktreeProblem::BranchInUse };

	assert_errors_round_trip(vec![
		(SessionCreateError::from(project_not_found()), error_code::PROJECT_NOT_FOUND, "projectNotFound"),
		(SessionCreateError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(SessionCreateError::from(agent_not_found), error_code::AGENT_NOT_FOUND, "agentNotFound"),
		(SessionCreateError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(SessionCreateError::from(model_not_offered()), error_code::MODEL_NOT_OFFERED, "modelNotOffered"),
		(SessionCreateError::from(mode_not_offered()), error_code::MODE_NOT_OFFERED, "modeNotOffered"),
		(SessionCreateError::from(worktree_not_possible), error_code::WORKTREE_NOT_POSSIBLE, "worktreeNotPossible"),
		(SessionCreateError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
	])?;

	assert_errors_round_trip(vec![
		(SessionOpenError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(SessionOpenError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(SessionOpenError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
	])?;

	assert_errors_round_trip(vec![(
		SessionCloseError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	assert_errors_round_trip(vec![(
		SessionSettleError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	assert_errors_round_trip(vec![(
		SessionBringBackError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	assert_errors_round_trip(vec![(
		SessionDeleteError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	return Ok(());
}

#[test]
fn every_error_of_the_methods_that_drive_a_turn_comes_back_the_same() -> TestResult {
	let session = samples::session_identifier;
	let turn_running = reason::TurnRunning { session: session() };
	let queue_full = reason::QueueFull { session: session(), maximum: 20 };
	let option_not_found = reason::ConfigurationOptionNotFound { session: session(), option: configuration_option() };
	let value_invalid = reason::ConfigurationOptionValueInvalid { session: session(), option: configuration_option() };
	let effort_not_set =
		reason::EffortNotSet { session: session(), model: "large".to_owned(), effort: "high".to_owned() };

	assert_errors_round_trip(vec![
		(SessionPromptError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(SessionPromptError::from(session_not_open()), error_code::SESSION_NOT_OPEN, "sessionNotOpen"),
		(SessionPromptError::from(turn_running), error_code::TURN_RUNNING, "turnRunning"),
		(SessionPromptError::from(queue_full), error_code::QUEUE_FULL, "queueFull"),
		(SessionPromptError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
	])?;

	assert_errors_round_trip(vec![
		(SessionCancelError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(SessionCancelError::from(session_not_open()), error_code::SESSION_NOT_OPEN, "sessionNotOpen"),
	])?;

	assert_errors_round_trip(vec![(
		SessionCancelStartedError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	assert_errors_round_trip(vec![
		(
			SessionSetConfigurationOptionError::from(session_not_found()),
			error_code::SESSION_NOT_FOUND,
			"sessionNotFound",
		),
		(SessionSetConfigurationOptionError::from(session_not_open()), error_code::SESSION_NOT_OPEN, "sessionNotOpen"),
		(
			SessionSetConfigurationOptionError::from(option_not_found),
			error_code::CONFIGURATION_OPTION_NOT_FOUND,
			"configurationOptionNotFound",
		),
		(
			SessionSetConfigurationOptionError::from(value_invalid),
			error_code::CONFIGURATION_OPTION_VALUE_INVALID,
			"configurationOptionValueInvalid",
		),
		(SessionSetConfigurationOptionError::from(effort_not_set), error_code::EFFORT_NOT_SET, "effortNotSet"),
		(
			SessionSetConfigurationOptionError::from(folder_missing()),
			error_code::PROJECT_FOLDER_MISSING,
			"projectFolderMissing",
		),
		(SessionSetConfigurationOptionError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(SessionSetConfigurationOptionError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
	])?;

	return Ok(());
}

#[test]
fn every_error_of_an_image_comes_back_the_same() -> TestResult {
	let media_type = ImageMediaType::Gif;
	let not_taken =
		reason::ImagesNotTaken { agent: AgentIdentifier::new("pi"), model: Some("example/large".to_owned()) };
	let type_not_taken = reason::ImageTypeNotTaken {
		position: 1,
		media_type: media_type.clone(),
		media_types: vec![ImageMediaType::Png, ImageMediaType::Jpeg],
	};

	let too_large = reason::ImageTooLarge { position: 2, length: 12, maximum: 10 };
	let invalid = reason::ImageInvalid { position: 0, media_type };
	let prompt_too_large = reason::PromptTooLarge { length: 30, maximum: 20 };
	let image = ImageIdentifier::new("image-0");
	let not_found = reason::ImageNotFound { session: samples::session_identifier(), image };

	assert_errors_round_trip(vec![
		(SessionPromptError::from(not_taken), error_code::IMAGES_NOT_TAKEN, "imagesNotTaken"),
		(SessionPromptError::from(type_not_taken), error_code::IMAGE_TYPE_NOT_TAKEN, "imageTypeNotTaken"),
		(SessionPromptError::from(too_large), error_code::IMAGE_TOO_LARGE, "imageTooLarge"),
		(SessionPromptError::from(invalid), error_code::IMAGE_INVALID, "imageInvalid"),
		(SessionPromptError::from(prompt_too_large), error_code::PROMPT_TOO_LARGE, "promptTooLarge"),
	])?;

	assert_errors_round_trip(vec![
		(SessionReadImageError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(SessionReadImageError::from(not_found), error_code::IMAGE_NOT_FOUND, "imageNotFound"),
	])?;

	let no_worktree = reason::WorktreeNotFound {
		session: samples::session_identifier(),
		folder: "/work/Worktrees/jade/x".to_owned(),
	};

	assert_errors_round_trip(vec![
		(SessionReadWorktreeOutputError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(SessionReadWorktreeOutputError::from(no_worktree), error_code::WORKTREE_NOT_FOUND, "worktreeNotFound"),
	])?;

	return Ok(());
}

#[test]
fn every_error_of_the_files_comes_back_the_same() -> TestResult {
	let path = || return "../secret".to_owned();
	let outside = || return reason::MentionOutside { path: path() };
	let invalid = || return reason::MentionInvalid { path: path() };
	let project_not_found = reason::ProjectNotFound { project: ProjectIdentifier::new("project") };

	assert_errors_round_trip(vec![
		(SessionPromptError::from(outside()), error_code::MENTION_OUTSIDE, "mentionOutside"),
		(SessionPromptError::from(invalid()), error_code::MENTION_INVALID, "mentionInvalid"),
	])?;

	assert_errors_round_trip(vec![
		(QueueEditError::from(outside()), error_code::MENTION_OUTSIDE, "mentionOutside"),
		(QueueEditError::from(invalid()), error_code::MENTION_INVALID, "mentionInvalid"),
	])?;

	assert_errors_round_trip(vec![(
		SessionSearchFilesError::from(session_not_found()),
		error_code::SESSION_NOT_FOUND,
		"sessionNotFound",
	)])?;

	return assert_errors_round_trip(vec![(
		ProjectSearchFilesError::from(project_not_found),
		error_code::PROJECT_NOT_FOUND,
		"projectNotFound",
	)]);
}

#[test]
fn every_error_of_the_queue_methods_comes_back_the_same() -> TestResult {
	let session = samples::session_identifier;
	let message = MessageIdentifier::new("message-3");
	let not_found = || return reason::QueuedPromptNotFound { session: session(), message: message.clone() };
	let image_not_found = reason::ImageNotFound { session: session(), image: ImageIdentifier::new("image-0") };
	let too_large = reason::PromptTooLarge { length: 30, maximum: 20 };
	let not_taken = || return reason::ImagesNotTaken { agent: AgentIdentifier::new("pi"), model: None };
	let type_not_taken = || {
		return reason::ImageTypeNotTaken {
			position: 1,
			media_type: ImageMediaType::Gif,
			media_types: vec![ImageMediaType::Png],
		};
	};

	assert_errors_round_trip(vec![
		(QueueEditError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QueueEditError::from(not_found()), error_code::QUEUED_PROMPT_NOT_FOUND, "queuedPromptNotFound"),
		(QueueEditError::from(image_not_found), error_code::IMAGE_NOT_FOUND, "imageNotFound"),
		(QueueEditError::from(too_large), error_code::PROMPT_TOO_LARGE, "promptTooLarge"),
	])?;

	assert_errors_round_trip(vec![
		(QueueRemoveError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QueueRemoveError::from(not_found()), error_code::QUEUED_PROMPT_NOT_FOUND, "queuedPromptNotFound"),
	])?;

	assert_errors_round_trip(vec![
		(QueueMoveError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QueueMoveError::from(not_found()), error_code::QUEUED_PROMPT_NOT_FOUND, "queuedPromptNotFound"),
	])?;

	assert_errors_round_trip(vec![
		(QueueSendNowError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QueueSendNowError::from(session_not_open()), error_code::SESSION_NOT_OPEN, "sessionNotOpen"),
		(QueueSendNowError::from(not_found()), error_code::QUEUED_PROMPT_NOT_FOUND, "queuedPromptNotFound"),
		(QueueSendNowError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(QueueSendNowError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(QueueSendNowError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
		(QueueSendNowError::from(not_taken()), error_code::IMAGES_NOT_TAKEN, "imagesNotTaken"),
		(QueueSendNowError::from(type_not_taken()), error_code::IMAGE_TYPE_NOT_TAKEN, "imageTypeNotTaken"),
	])?;

	assert_errors_round_trip(vec![
		(QueueContinueError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QueueContinueError::from(session_not_open()), error_code::SESSION_NOT_OPEN, "sessionNotOpen"),
		(QueueContinueError::from(folder_missing()), error_code::PROJECT_FOLDER_MISSING, "projectFolderMissing"),
		(QueueContinueError::from(not_ready()), error_code::AGENT_NOT_READY, "agentNotReady"),
		(QueueContinueError::from(reason::HostStopping {}), error_code::HOST_STOPPING, "hostStopping"),
		(QueueContinueError::from(not_taken()), error_code::IMAGES_NOT_TAKEN, "imagesNotTaken"),
		(QueueContinueError::from(type_not_taken()), error_code::IMAGE_TYPE_NOT_TAKEN, "imageTypeNotTaken"),
	])?;

	return Ok(());
}

#[test]
fn an_agent_that_takes_no_images_is_named_with_its_model() {
	let agent = AgentIdentifier::new("pi");
	let on_a_model = reason::ImagesNotTaken { agent: agent.clone(), model: Some("example/large".to_owned()) };
	let without_a_model = reason::ImagesNotTaken { agent, model: None };

	assert_eq!(on_a_model.to_string(), "the agent pi does not take images on the model example/large");
	assert_eq!(without_a_model.to_string(), "the agent pi does not take images");
}

#[test]
fn every_error_of_the_answer_methods_comes_back_the_same() -> TestResult {
	let session = samples::session_identifier;
	let request_not_found = reason::PermissionRequestNotFound { session: session(), request: permission_request() };
	let status = PermissionRequestStatus::Answered;
	let request_not_pending =
		reason::PermissionRequestNotPending { session: session(), request: permission_request(), status };
	let option = PermissionOptionIdentifier::new("x");
	let option_not_found =
		reason::PermissionOptionNotFound { session: session(), request: permission_request(), option };

	assert_errors_round_trip(vec![
		(PermissionAnswerError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(
			PermissionAnswerError::from(request_not_found),
			error_code::PERMISSION_REQUEST_NOT_FOUND,
			"permissionRequestNotFound",
		),
		(
			PermissionAnswerError::from(request_not_pending),
			error_code::PERMISSION_REQUEST_NOT_PENDING,
			"permissionRequestNotPending",
		),
		(
			PermissionAnswerError::from(option_not_found),
			error_code::PERMISSION_OPTION_NOT_FOUND,
			"permissionOptionNotFound",
		),
	])?;

	let question_not_found = reason::QuestionNotFound { session: session(), question: question() };
	let status = QuestionStatus::Cancelled;
	let question_not_pending = reason::QuestionNotPending { session: session(), question: question(), status };
	let answer_invalid = reason::AnswerInvalid { session: session(), question: question() };

	assert_errors_round_trip(vec![
		(QuestionAnswerError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(QuestionAnswerError::from(question_not_found), error_code::QUESTION_NOT_FOUND, "questionNotFound"),
		(QuestionAnswerError::from(question_not_pending), error_code::QUESTION_NOT_PENDING, "questionNotPending"),
		(QuestionAnswerError::from(answer_invalid), error_code::ANSWER_INVALID, "answerInvalid"),
	])?;

	return Ok(());
}

#[test]
fn every_error_of_the_setting_methods_comes_back_the_same() -> TestResult {
	let plugin = || return PluginIdentifier::new("pi");
	let key = || return "arguments".to_owned();

	let plugin_not_found = reason::PluginNotFound { plugin: plugin() };
	let setting_not_found = reason::SettingNotFound { plugin: plugin(), key: key() };
	let set_in_file = reason::SettingSetInFile { plugin: plugin(), key: key() };
	let problem = "expected a list of texts, found a integer".to_owned();
	let value_invalid = reason::SettingValueInvalid { plugin: plugin(), key: key(), problem };

	assert_errors_round_trip(vec![
		(SettingSetError::from(plugin_not_found), error_code::PLUGIN_NOT_FOUND, "pluginNotFound"),
		(SettingSetError::from(setting_not_found), error_code::SETTING_NOT_FOUND, "settingNotFound"),
		(SettingSetError::from(set_in_file), error_code::SETTING_SET_IN_FILE, "settingSetInFile"),
		(SettingSetError::from(value_invalid), error_code::SETTING_VALUE_INVALID, "settingValueInvalid"),
	])?;

	return Ok(());
}

#[test]
fn every_error_of_the_switch_of_a_plugin_comes_back_the_same() -> TestResult {
	let plugin = || return PluginIdentifier::new("pi");
	let sessions = HostSessions { working: 2, waiting_for_person: 1, starting: 0 };

	let plugin_not_found = reason::PluginNotFound { plugin: plugin() };
	let set_in_file = reason::SettingSetInFile { plugin: plugin(), key: "enabled".to_owned() };
	let working = reason::SessionsWorking { sessions };

	return assert_errors_round_trip(vec![
		(PluginSwitchError::from(plugin_not_found), error_code::PLUGIN_NOT_FOUND, "pluginNotFound"),
		(PluginSwitchError::from(set_in_file), error_code::SETTING_SET_IN_FILE, "settingSetInFile"),
		(PluginSwitchError::from(working), error_code::SESSIONS_WORKING, "sessionsWorking"),
	]);
}

#[test]
fn every_error_of_the_changes_comes_back_the_same() -> TestResult {
	let plugin = || return PluginIdentifier::new("git");
	let view_not_found = || return reason::ViewNotFound { plugin: plugin() };
	let failed = reason::ViewFailed { plugin: plugin(), problem: "git is not there".to_owned() };

	assert_errors_round_trip(vec![
		(ChangesRefreshError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(ChangesRefreshError::from(view_not_found()), error_code::VIEW_NOT_FOUND, "viewNotFound"),
	])?;

	return assert_errors_round_trip(vec![
		(ChangesReadFileError::from(session_not_found()), error_code::SESSION_NOT_FOUND, "sessionNotFound"),
		(ChangesReadFileError::from(view_not_found()), error_code::VIEW_NOT_FOUND, "viewNotFound"),
		(ChangesReadFileError::from(failed), error_code::VIEW_FAILED, "viewFailed"),
	]);
}

#[test]
fn an_error_that_applies_to_every_method_is_not_a_method_error() {
	let invalid = ErrorObject::new(error_code::INVALID_PARAMS, "missing field session");
	let later = ErrorObject::new(-32050, "added later").with_data(json!({ "reason": "addedLater" }));

	assert_eq!(SessionPromptError::from_error_object(&invalid), None);
	assert_eq!(SessionPromptError::from_error_object(&later), None);
}

#[test]
fn an_error_whose_code_does_not_match_its_reason_is_not_read() {
	let object = ErrorObject::new(error_code::TURN_RUNNING, "a turn is running")
		.with_data(json!({ "reason": "sessionNotFound", "session": "s1" }));

	assert_eq!(SessionPromptError::from_error_object(&object), None);
}

#[test]
fn the_errors_of_the_socket_stay_as_t_0005_sends_them() -> TestResult {
	let client = VersionRange { minimum: ProtocolVersion(2), maximum: ProtocolVersion(3) };
	let host = VersionRange { minimum: ProtocolVersion(1), maximum: ProtocolVersion(1) };
	let no_common_version = NoCommonVersion { client, host };

	let object = no_common_version.to_error_object()?;

	assert_eq!(object.code, error_code::NO_COMMON_VERSION);
	assert_eq!(object.data, Some(serde_json::to_value(no_common_version)?));
	assert_eq!(NoCommonVersion::from_error_object(&object), Some(no_common_version));

	let resynchronization = |message| return ErrorObject::new(error_code::RESYNCHRONIZATION_REQUIRED, message);
	let behind = resynchronization("behind").with_data(json!({ "oldestSequence": 7 }));
	let ahead = resynchronization("ahead").with_data(json!({ "latestSequence": 9 }));
	let too_long =
		ErrorObject::new(error_code::MESSAGE_TOO_LONG, "too long").with_data(json!({ "length": 20, "maximum": 10 }));
	let unknown_topic = ErrorObject::new(error_code::UNKNOWN_TOPIC, "there is no topic x");

	let errors = [
		(behind, SubscribeError::BehindRetention { oldest_sequence: 7 }),
		(ahead, SubscribeError::AheadOfTopic { latest_sequence: 9 }),
		(too_long, SubscribeError::MessageTooLong { length: 20, maximum: 10 }),
		(unknown_topic, SubscribeError::UnknownTopic),
	];

	for (object, error) in errors {
		assert_eq!(SubscribeError::from_error_object(&object), Some(error.clone()));
		assert_eq!(SubscribeError::from_error_object(&error.to_error_object()?), Some(error));
	}

	assert_eq!(SubscribeError::UnknownTopic.to_error_object()?.data, None);

	return Ok(());
}
