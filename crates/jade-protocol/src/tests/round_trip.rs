//! Every value of the contract comes back the same after JSON (D-0071).

use super::TestResult;
use super::assert_round_trip;
use super::samples;
use crate::AgentIdentifier;
use crate::AgentListResult;
use crate::AgentState;
use crate::Capabilities;
use crate::ChangeScope;
use crate::ClientInformation;
use crate::ConfigurationOptionCategory;
use crate::ConfigurationOptionControl;
use crate::ConfigurationOptionIdentifier;
use crate::ConfigurationOptionValue;
use crate::ContentBlock;
use crate::ContextPartKind;
use crate::FailedPlugin;
use crate::HostSessions;
use crate::HostStatusResult;
use crate::Icon;
use crate::ImageIdentifier;
use crate::ImageMediaType;
use crate::InitializeParameters;
use crate::LoadedPlugin;
use crate::MessageIdentifier;
use crate::MessageRole;
use crate::ModelChoice;
use crate::PermissionAnswerParameters;
use crate::PermissionContent;
use crate::PermissionOptionIdentifier;
use crate::PermissionOptionKind;
use crate::PermissionRequestIdentifier;
use crate::PermissionRequestStatus;
use crate::PlanEntryPriority;
use crate::PlanEntryStatus;
use crate::PluginIdentifier;
use crate::PluginSwitchParameters;
use crate::Project;
use crate::ProjectAddParameters;
use crate::ProjectListRepositoriesParameters;
use crate::ProjectListResult;
use crate::ProjectRemoveParameters;
use crate::ProjectRenameParameters;
use crate::ProjectRepositories;
use crate::ProjectSetMarkParameters;
use crate::ProjectSetWorktreesParameters;
use crate::ProjectWorktrees;
use crate::PromptContent;
use crate::QuestionAnswer;
use crate::QuestionAnswerParameters;
use crate::QuestionIdentifier;
use crate::QuestionInput;
use crate::QuestionStatus;
use crate::QueueEditParameters;
use crate::QueueMoveParameters;
use crate::QueuePause;
use crate::QueuedContent;
use crate::QueuedPromptParameters;
use crate::SUPPORTED_VERSIONS;
use crate::Session;
use crate::SessionCreateParameters;
use crate::SessionDeleteOutcome;
use crate::SessionDeleteResult;
use crate::SessionListResult;
use crate::SessionParameters;
use crate::SessionPromptParameters;
use crate::SessionPromptResult;
use crate::SessionReadImageParameters;
use crate::SessionReadWorktreeOutputParameters;
use crate::SessionSetConfigurationOptionParameters;
use crate::SessionState;
use crate::SettingControl;
use crate::SettingListResult;
use crate::SettingSetParameters;
use crate::SettingSource;
use crate::SettingValue;
use crate::StopReason;
use crate::SubscriptionIdentifier;
use crate::SubscriptionUpdate;
use crate::ToolCallCategory;
use crate::ToolCallStatus;
use crate::TranscriptEntry;
use crate::TurnState;
use crate::Update;
use crate::WorktreeChoice;
use crate::WorktreeHoldKind;
use crate::WorktreeOutput;
use crate::WorktreeProblem;
use crate::WorktreeState;
use crate::method::Empty;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::collections::BTreeSet;
use std::fmt::Debug;

/// Checks that the samples hold every variant that this version knows, and
/// one that it does not.
pub fn assert_covers<'a>(tags: impl IntoIterator<Item = &'a str>, known: &[&str]) {
	let tags: BTreeSet<&str> = tags.into_iter().collect();
	let missing: Vec<&&str> = known.iter().filter(|tag| !tags.contains(**tag)).collect();

	assert!(missing.is_empty(), "the samples miss {missing:?}");
	assert!(tags.iter().any(|tag| !known.contains(tag)), "the samples miss an unknown variant");
}

/// Checks every value that a string enum knows, and one that it does not.
fn assert_string_enum_round_trip<T>(known: &[&str]) -> TestResult
where
	T: From<String> + Serialize + DeserializeOwned + PartialEq + Debug,
{
	for value in known.iter().copied().chain(["addedLater"]) {
		assert_round_trip(&T::from(value.to_owned()))?;
	}

	return Ok(());
}

#[test]
fn every_update_comes_back_the_same() -> TestResult {
	let updates = samples::updates();

	assert_covers(updates.iter().map(Update::tag), Update::KNOWN);

	for (sequence, payload) in (1..).zip(updates) {
		assert_round_trip(&payload)?;
		assert_round_trip(&SubscriptionUpdate { subscription: SubscriptionIdentifier(1), sequence, payload })?;
	}

	return Ok(());
}

/// A client or a host from before T-0156 writes neither `takesText` nor
/// `text`, and gets neither when they say nothing.
#[test]
fn a_choice_without_a_text_is_written_as_it_was_before_there_was_one() -> TestResult {
	let input = json!({ "type": "choice", "options": [{ "identifier": "yes", "label": "Yes" }], "multiple": false });
	let answer = json!({ "type": "choice", "options": ["yes"] });

	let QuestionInput::Choice(choice) = serde_json::from_value(input.clone())? else {
		return Err("a choice".into());
	};

	assert!(!choice.takes_text);
	assert_eq!(serde_json::to_value(QuestionInput::Choice(choice))?, input);

	let QuestionAnswer::Choice(picked) = serde_json::from_value(answer.clone())? else {
		return Err("a choice".into());
	};

	assert_eq!(picked.text, None);
	assert_eq!(serde_json::to_value(QuestionAnswer::Choice(picked))?, answer);

	return Ok(());
}

#[test]
fn the_samples_hold_every_variant_of_every_union() {
	let snapshot = samples::session_snapshot();
	let options = samples::configuration_options();
	let agents = samples::agents();

	assert_covers(snapshot.transcript.iter().map(TranscriptEntry::tag), TranscriptEntry::KNOWN);
	assert_covers(samples::content_blocks().iter().map(ContentBlock::tag), ContentBlock::KNOWN);
	assert_covers(samples::prompt().iter().map(PromptContent::tag), PromptContent::KNOWN);
	assert_covers(samples::permission_contents().iter().map(PermissionContent::tag), PermissionContent::KNOWN);
	assert_covers(samples::question_answers().iter().map(QuestionAnswer::tag), QuestionAnswer::KNOWN);
	assert_covers(samples::queued_contents().iter().map(QueuedContent::tag), QueuedContent::KNOWN);
	assert_covers(snapshot.questions.iter().map(|question| question.input.tag()), QuestionInput::KNOWN);
	assert_covers(options.iter().map(|option| option.control.tag()), ConfigurationOptionControl::KNOWN);

	assert_covers(
		samples::configuration_option_values().iter().map(ConfigurationOptionValue::tag),
		ConfigurationOptionValue::KNOWN,
	);

	assert_covers(agents.iter().filter_map(|agent| agent.icon.as_ref()).map(Icon::tag), Icon::KNOWN);

	let settings = samples::plugin_settings().settings;

	assert_covers(settings.iter().map(|setting| setting.control.tag()), SettingControl::KNOWN);
	assert_covers(samples::setting_values().iter().map(SettingValue::tag), SettingValue::KNOWN);
	assert_covers(samples::worktree_choices().iter().map(WorktreeChoice::tag), WorktreeChoice::KNOWN);
}

#[test]
fn the_samples_hold_every_value_of_the_string_enums_of_the_model() {
	let agents = samples::agents();
	let sessions = samples::sessions();
	let tool_calls = samples::tool_calls();
	let plan = samples::plan();
	let options = samples::configuration_options();
	let requests = samples::permission_requests();
	let questions = samples::questions();

	let change_scopes: Vec<ChangeScope> = samples::permission_contents()
		.into_iter()
		.filter_map(|content| {
			return match content {
				PermissionContent::Change(change) => Some(change.scope),
				_ => None,
			};
		})
		.collect();

	let stop_reasons = samples::stop_reasons();

	assert_covers(agents.iter().map(|agent| agent.state.as_str()), AgentState::KNOWN);
	assert_covers(sessions.iter().map(|session| session.state.as_str()), SessionState::KNOWN);
	assert_covers(tool_calls.iter().map(|tool_call| tool_call.category.as_str()), ToolCallCategory::KNOWN);
	assert_covers(tool_calls.iter().map(|tool_call| tool_call.status.as_str()), ToolCallStatus::KNOWN);
	assert_covers(plan.entries.iter().map(|entry| entry.priority.as_str()), PlanEntryPriority::KNOWN);
	assert_covers(plan.entries.iter().map(|entry| entry.status.as_str()), PlanEntryStatus::KNOWN);
	assert_covers(options.iter().map(|option| option.category.as_str()), ConfigurationOptionCategory::KNOWN);
	assert_covers(requests.iter().map(|request| request.status.as_str()), PermissionRequestStatus::KNOWN);
	assert_covers(requests[0].options.iter().map(|option| option.kind.as_str()), PermissionOptionKind::KNOWN);
	assert_covers(change_scopes.iter().map(ChangeScope::as_str), ChangeScope::KNOWN);
	assert_covers(questions.iter().map(|question| question.status.as_str()), QuestionStatus::KNOWN);
	assert_covers(stop_reasons.iter().map(StopReason::as_str), StopReason::KNOWN);
	assert_covers(samples::queue_pauses().iter().map(QueuePause::as_str), QueuePause::KNOWN);
	assert_covers(samples::context_parts().iter().map(|part| part.kind.as_str()), ContextPartKind::KNOWN);

	let settings = samples::plugin_settings().settings;

	assert_covers(settings.iter().map(|setting| setting.source.as_str()), SettingSource::KNOWN);

	let worktrees = samples::session_worktrees();

	assert_covers(worktrees.iter().map(|worktree| worktree.state.as_str()), WorktreeState::KNOWN);

	let holds = samples::worktree_check().holds;

	assert_covers(holds.iter().map(|hold| hold.kind.as_str()), WorktreeHoldKind::KNOWN);
}

#[test]
fn every_value_of_every_string_enum_comes_back_the_same() -> TestResult {
	assert_string_enum_round_trip::<AgentState>(AgentState::KNOWN)?;
	assert_string_enum_round_trip::<ChangeScope>(ChangeScope::KNOWN)?;
	assert_string_enum_round_trip::<ConfigurationOptionCategory>(ConfigurationOptionCategory::KNOWN)?;
	assert_string_enum_round_trip::<ContextPartKind>(ContextPartKind::KNOWN)?;
	assert_string_enum_round_trip::<ImageMediaType>(ImageMediaType::KNOWN)?;
	assert_string_enum_round_trip::<MessageRole>(MessageRole::KNOWN)?;
	assert_string_enum_round_trip::<PermissionOptionKind>(PermissionOptionKind::KNOWN)?;
	assert_string_enum_round_trip::<PermissionRequestStatus>(PermissionRequestStatus::KNOWN)?;
	assert_string_enum_round_trip::<PlanEntryPriority>(PlanEntryPriority::KNOWN)?;
	assert_string_enum_round_trip::<PlanEntryStatus>(PlanEntryStatus::KNOWN)?;
	assert_string_enum_round_trip::<QuestionStatus>(QuestionStatus::KNOWN)?;
	assert_string_enum_round_trip::<QueuePause>(QueuePause::KNOWN)?;
	assert_string_enum_round_trip::<SessionDeleteOutcome>(SessionDeleteOutcome::KNOWN)?;
	assert_string_enum_round_trip::<SessionState>(SessionState::KNOWN)?;
	assert_string_enum_round_trip::<SettingSource>(SettingSource::KNOWN)?;
	assert_string_enum_round_trip::<StopReason>(StopReason::KNOWN)?;
	assert_string_enum_round_trip::<ToolCallCategory>(ToolCallCategory::KNOWN)?;
	assert_string_enum_round_trip::<ToolCallStatus>(ToolCallStatus::KNOWN)?;
	assert_string_enum_round_trip::<TurnState>(TurnState::KNOWN)?;
	assert_string_enum_round_trip::<WorktreeHoldKind>(WorktreeHoldKind::KNOWN)?;
	assert_string_enum_round_trip::<WorktreeProblem>(WorktreeProblem::KNOWN)?;
	assert_string_enum_round_trip::<WorktreeState>(WorktreeState::KNOWN)?;

	return Ok(());
}

#[test]
fn the_parameters_and_results_of_every_method_come_back_the_same() -> TestResult {
	let session = samples::session_identifier;
	let project = samples::project().identifier;

	assert_round_trip(&Empty {})?;
	assert_round_trip(&())?;

	for client in [Some(ClientInformation { name: "Phone".to_owned() }), None] {
		assert_round_trip(&InitializeParameters {
			versions: SUPPORTED_VERSIONS,
			capabilities: Capabilities::default(),
			client,
		})?;
	}

	assert_round_trip(&HostStatusResult {
		version: "0.1.0".to_owned(),
		state_directory: "/Users/person/Library/Application Support/Jade".to_owned(),
		socket: "/Users/person/Library/Application Support/Jade/host.socket".to_owned(),
		loaded_plugins: vec![LoadedPlugin {
			identifier: PluginIdentifier::new("claude-code"),
			version: "0.1.0".to_owned(),
			off: true,
		}],
		failed_plugins: vec![FailedPlugin { plugin: "pi".to_owned(), reason: "the manifest has no name".to_owned() }],
		configuration_problems: vec!["plugins.pi.settings.model is not a setting".to_owned()],
		environment_captured: false,
		environment_problem: Some("the login shell timed out".to_owned()),
		sessions: Some(HostSessions { working: 2, waiting_for_person: 1, starting: 0 }),
	})?;

	assert_round_trip(&AgentListResult { agents: samples::agents(), sequence: 7 })?;
	assert_round_trip(&SessionListResult { sessions: samples::sessions(), sequence: 12 })?;
	let choices = [
		None,
		Some(ModelChoice { model: "opus".to_owned(), effort: None }),
		Some(ModelChoice { model: "opus".to_owned(), effort: Some("high".to_owned()) }),
	];

	for model in choices {
		for project in [Some(project.clone()), None] {
			assert_round_trip(&SessionCreateParameters {
				project,
				agent: AgentIdentifier::new("pi"),
				model: model.clone(),
				mode: model.as_ref().map(|_| return "plan".to_owned()),
				worktrees: Vec::new(),
			})?;
		}
	}

	assert_round_trip(&samples::session())?;
	assert_round_trip(&Session { project: None, ..samples::session() })?;
	assert_round_trip(&SessionParameters { session: session() })?;
	assert_round_trip(&SessionPromptParameters { session: session(), prompt: samples::prompt() })?;

	for queued in [false, true] {
		assert_round_trip(&SessionPromptResult { message: MessageIdentifier::new("message-0"), queued })?;
	}

	assert_round_trip(&QueuedPromptParameters { session: session(), message: MessageIdentifier::new("message-3") })?;
	assert_round_trip(&QueueEditParameters {
		session: session(),
		message: MessageIdentifier::new("message-3"),
		content: samples::queued_contents(),
	})?;

	for before in [None, Some(MessageIdentifier::new("message-4"))] {
		let message = MessageIdentifier::new("message-3");

		assert_round_trip(&QueueMoveParameters { session: session(), message, before })?;
	}

	assert_round_trip(&SessionReadImageParameters { session: session(), image: ImageIdentifier::new("image-0") })?;
	assert_round_trip(&samples::prompt_image())?;
	assert_round_trip(&SessionDeleteResult { outcome: SessionDeleteOutcome::Settled })?;

	for value in samples::configuration_option_values() {
		for effort in [None, Some("high".to_owned())] {
			let option = ConfigurationOptionIdentifier::new("model");
			let value = value.clone();

			assert_round_trip(&SessionSetConfigurationOptionParameters { session: session(), option, value, effort })?;
		}
	}

	assert_round_trip(&PermissionAnswerParameters {
		session: session(),
		request: PermissionRequestIdentifier::new("request-0"),
		option: PermissionOptionIdentifier::new("option-0"),
	})?;

	for answer in samples::question_answers() {
		let question = QuestionIdentifier::new("question-0");

		assert_round_trip(&QuestionAnswerParameters { session: session(), question, answer })?;
	}

	assert_round_trip(&SettingListResult {
		plugins: vec![samples::plugin_settings()],
		host: Some(samples::plugin_settings()),
		sequence: 4,
	})?;
	assert_round_trip(&samples::plugin_settings())?;

	for value in samples::setting_values().into_iter().map(Some).chain([None]) {
		let plugin = PluginIdentifier::new("pi");

		assert_round_trip(&SettingSetParameters { plugin, key: "arguments".to_owned(), value })?;
	}

	return Ok(());
}

#[test]
fn the_parameters_and_results_of_the_project_methods_come_back_the_same() -> TestResult {
	let project = samples::project().identifier;

	assert_round_trip(&ProjectListResult { projects: vec![samples::project()], sequence: 3 })?;
	assert_round_trip(&ProjectAddParameters { folder: "/work/jade".to_owned(), name: Some("Jade".to_owned()) })?;
	assert_round_trip(&ProjectAddParameters { folder: "/work/jade".to_owned(), name: None })?;
	assert_round_trip(&ProjectRenameParameters { project: project.clone(), name: "Jade".to_owned() })?;

	for choice in [None, Some(None), Some(Some("square-pen".to_owned()))] {
		assert_round_trip(&ProjectSetMarkParameters { project: project.clone(), icon: choice.clone(), color: choice })?;
	}

	for command in [None, Some(None), Some(Some("git twig remove \"$JADE_WORKTREE\"".to_owned()))] {
		assert_round_trip(&ProjectSetWorktreesParameters {
			project: project.clone(),
			new_worktree: command.as_ref().map(Option::is_some),
			create_command: command.clone(),
			remove_command: command,
		})?;
	}

	assert_round_trip(&ProjectRemoveParameters { project })?;
	assert_round_trip(&samples::project())?;

	return Ok(());
}

#[test]
fn the_parameters_and_results_about_worktrees_come_back_the_same() -> TestResult {
	for worktrees in [Vec::new(), samples::worktree_choices()] {
		assert_round_trip(&SessionCreateParameters {
			project: Some(samples::project().identifier),
			agent: AgentIdentifier::new("pi"),
			model: None,
			mode: None,
			worktrees,
		})?;
	}

	assert_round_trip(&SessionReadWorktreeOutputParameters {
		session: samples::session_identifier(),
		folder: "/work/Worktrees/host/fix".to_owned(),
	})?;

	assert_round_trip(&ProjectListRepositoriesParameters { project: samples::project().identifier })?;
	assert_round_trip(&samples::project_repositories())?;
	assert_round_trip(&samples::worktree_check())?;

	// What the host says and a plugin leaves out.
	let answer = serde_json::json!({ "repositories": [{ "folder": "/work", "worktrees": [{ "folder": "/fix" }] }] });
	let repositories: ProjectRepositories = serde_json::from_value(answer)?;

	assert_eq!(repositories.repositories[0].worktrees_folder, "");
	assert_eq!(repositories.repositories[0].worktrees[0].sessions, []);

	for truncated in [false, true] {
		assert_round_trip(&WorktreeOutput { text: "Preparing worktree\n".to_owned(), truncated })?;
	}

	return Ok(());
}

#[test]
fn a_project_of_an_older_host_has_no_choice_of_worktrees() -> TestResult {
	let mut project = serde_json::to_value(samples::project())?;
	project.as_object_mut().expect("a project is an object").remove("worktrees");

	let project: Project = serde_json::from_value(project)?;

	assert_eq!(project, Project { worktrees: ProjectWorktrees::default(), ..samples::project() });

	return Ok(());
}

#[test]
fn the_parameters_of_the_switch_of_a_plugin_come_back_the_same() -> TestResult {
	for ends_work in [false, true] {
		let plugin = PluginIdentifier::new("pi");

		assert_round_trip(&PluginSwitchParameters { plugin, enabled: false, ends_work })?;
	}

	return Ok(());
}
