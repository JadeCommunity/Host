//! One value of every type of the contract, with every variant of every enum.

use crate::Agent;
use crate::AgentIdentifier;
use crate::AgentModel;
use crate::AgentSessionIdentifier;
use crate::AgentState;
use crate::AgentsSnapshot;
use crate::Answerer;
use crate::ArgumentsSettingControl;
use crate::ArgumentsSettingValue;
use crate::BooleanControl;
use crate::BooleanSettingControl;
use crate::BooleanSettingValue;
use crate::BooleanValue;
use crate::ChangeMarks;
use crate::ChangeScope;
use crate::ChangedFile;
use crate::ChangedFiles;
use crate::ChangedRepository;
use crate::ChangesSnapshot;
use crate::ChoiceAnswer;
use crate::ChoiceInput;
use crate::ConfigurationOption;
use crate::ConfigurationOptionCategory;
use crate::ConfigurationOptionChoice;
use crate::ConfigurationOptionControl;
use crate::ConfigurationOptionIdentifier;
use crate::ConfigurationOptionValue;
use crate::ConfigurationOptionsUpdate;
use crate::ConfirmationAnswer;
use crate::ConfirmationInput;
use crate::ContentBlock;
use crate::ContextPart;
use crate::ContextPartKind;
use crate::Cost;
use crate::Diff;
use crate::DiffIdentifier;
use crate::DiffUpdate;
use crate::DismissedAnswer;
use crate::EndedTurn;
use crate::ExistingWorktree;
use crate::FileChange;
use crate::Icon;
use crate::ImageContent;
use crate::ImageIdentifier;
use crate::ImageMediaType;
use crate::ImageSupport;
use crate::IndexSnapshot;
use crate::IntegerSettingControl;
use crate::IntegerSettingValue;
use crate::MessageChunk;
use crate::MessageIdentifier;
use crate::MessageRole;
use crate::MessageSender;
use crate::MessageUpdate;
use crate::NewWorktree;
use crate::NumberSettingControl;
use crate::NumberSettingValue;
use crate::PermissionContent;
use crate::PermissionOption;
use crate::PermissionOptionIdentifier;
use crate::PermissionOptionKind;
use crate::PermissionRequest;
use crate::PermissionRequestIdentifier;
use crate::PermissionRequestStatus;
use crate::PermissionRequestUpdate;
use crate::Plan;
use crate::PlanEntry;
use crate::PlanEntryIdentifier;
use crate::PlanEntryPriority;
use crate::PlanEntryStatus;
use crate::PlanUpdate;
use crate::PluginIdentifier;
use crate::PluginSettings;
use crate::Project;
use crate::ProjectIdentifier;
use crate::ProjectRemoved;
use crate::ProjectRepositories;
use crate::ProjectRepository;
use crate::ProjectWorktrees;
use crate::ProjectsSnapshot;
use crate::PromptContent;
use crate::PromptImage;
use crate::PromptQueue;
use crate::ProposedChange;
use crate::ProposedText;
use crate::Question;
use crate::QuestionAnswer;
use crate::QuestionIdentifier;
use crate::QuestionInput;
use crate::QuestionOption;
use crate::QuestionOptionIdentifier;
use crate::QuestionStatus;
use crate::QuestionUpdate;
use crate::QueuePause;
use crate::QueueUpdate;
use crate::QueuedContent;
use crate::QueuedImage;
use crate::QueuedPrompt;
use crate::QueuedPromptUpdate;
use crate::RepositoryWorktree;
use crate::SelectControl;
use crate::SelectValue;
use crate::SenderPurpose;
use crate::Session;
use crate::SessionDetailsUpdate;
use crate::SessionError;
use crate::SessionIdentifier;
use crate::SessionMarks;
use crate::SessionRemoved;
use crate::SessionSnapshot;
use crate::SessionState;
use crate::SessionWorktree;
use crate::Setting;
use crate::SettingChoice;
use crate::SettingControl;
use crate::SettingSource;
use crate::SettingValue;
use crate::SettingsSnapshot;
use crate::SlashCommand;
use crate::SlashCommandsUpdate;
use crate::StartedEntry;
use crate::StartedSnapshot;
use crate::StartedTotal;
use crate::StopReason;
use crate::SvgIcon;
use crate::SwitchState;
use crate::TextAnswer;
use crate::TextContent;
use crate::TextInput;
use crate::TextSettingControl;
use crate::TextSettingValue;
use crate::ThinkingContent;
use crate::Timestamp;
use crate::ToolCall;
use crate::ToolCallCategory;
use crate::ToolCallCommand;
use crate::ToolCallIdentifier;
use crate::ToolCallStatus;
use crate::ToolCallUpdate;
use crate::TranscriptEntry;
use crate::TranscriptMessage;
use crate::Turn;
use crate::TurnState;
use crate::TurnTimes;
use crate::TurnUpdate;
use crate::UnknownVariant;
use crate::Update;
use crate::Usage;
use crate::UsageUpdate;
use crate::VariablesSettingControl;
use crate::VariablesSettingValue;
use crate::View;
use crate::ViewKind;
use crate::ViewsSnapshot;
use crate::WorktreeCheck;
use crate::WorktreeChoice;
use crate::WorktreeHold;
use crate::WorktreeHoldKind;
use crate::WorktreeState;
use serde_json::Map;
use serde_json::json;
use std::collections::BTreeMap;

pub fn session_identifier() -> SessionIdentifier {
	return SessionIdentifier::new("01JADE0SESSION");
}

pub fn unknown_variant(tag: &str) -> UnknownVariant {
	let mut fields = Map::new();
	fields.insert("addedLater".to_owned(), json!({ "nested": [1, 2, 3] }));

	return UnknownVariant { tag: tag.to_owned(), fields };
}

pub fn content_blocks() -> Vec<ContentBlock> {
	return vec![
		ContentBlock::Thinking(ThinkingContent::new("The person wants a list.")),
		ContentBlock::Thinking(ThinkingContent {
			text: "A **list** it is.".to_owned(),
			started_at: Some(Timestamp(1_797_552_001_000)),
			ended_at: Some(Timestamp(1_797_552_007_000)),
		}),
		ContentBlock::Text(TextContent::new("Here is the **list**.")),
		ContentBlock::Image(ImageContent {
			image: ImageIdentifier::new("image-0"),
			media_type: ImageMediaType::Png,
			length: 68,
			width: 3,
			height: 2,
		}),
		ContentBlock::Unknown(unknown_variant("audio")),
	];
}

/// An image that a client sends. Its bytes are no real image, because nothing
/// here looks at them.
pub fn prompt_image() -> PromptImage {
	return PromptImage { media_type: ImageMediaType::Jpeg, data: "/9j/4A==".to_owned() };
}

pub fn image_support() -> ImageSupport {
	return ImageSupport {
		media_types: vec![ImageMediaType::Png, ImageMediaType::Unknown("image/addedLater".to_owned())],
	};
}

pub fn prompt() -> Vec<PromptContent> {
	return vec![
		PromptContent::Text(TextContent::new("List the files")),
		PromptContent::Image(prompt_image()),
		PromptContent::Unknown(unknown_variant("mention")),
	];
}

pub fn queue_pauses() -> Vec<QueuePause> {
	return vec![
		QueuePause::TurnNotFinished,
		QueuePause::HostStopped,
		QueuePause::ImagesNotTaken,
		QueuePause::NotReadable,
		QueuePause::WokenTooOften,
		QueuePause::Unknown("addedLater".to_owned()),
	];
}

pub fn prompt_queue() -> PromptQueue {
	let prompts = [("message-3", Vec::new()), ("message-4", message_senders())].map(|(message, senders)| {
		return QueuedPrompt { message: MessageIdentifier::new(message), content: content_blocks(), senders };
	});

	return PromptQueue {
		prompts: prompts.into(),
		reports: vec![SessionIdentifier::new("01JADE0STARTED")],
		paused: Some(QueuePause::WokenTooOften),
		wakes: Some(50),
	};
}

pub fn message_senders() -> Vec<MessageSender> {
	let purposes = [
		SenderPurpose::Brief,
		SenderPurpose::Message,
		SenderPurpose::Report,
		SenderPurpose::Unknown("addedLater".to_owned()),
	];

	return purposes
		.into_iter()
		.map(|purpose| {
			let turn = (purpose == SenderPurpose::Report).then(ended_turn);

			return MessageSender { session: SessionIdentifier::new("01JADE0STARTED"), purpose, turn };
		})
		.collect();
}

pub fn ended_turn() -> EndedTurn {
	return EndedTurn {
		started_at: Timestamp(1_797_552_000_000),
		ended_at: Some(Timestamp(1_797_552_072_000)),
		stop_reason: Some(StopReason::Cancelled),
		cost: Some(cost()),
	};
}

fn cost() -> Cost {
	return Cost { amount: 0.42, currency: "USD".to_owned() };
}

/// A started session that waits for the person and for sessions of its own, and one
/// that said nothing yet.
pub fn started_entries() -> Vec<StartedEntry> {
	let entry = StartedEntry {
		session: SessionIdentifier::new("01JADE0STARTED"),
		activity: Some("Run ls".to_owned()),
		since: Some(Timestamp(1_797_552_072_000)),
		last_turn: Some(ended_turn()),
		cost: Some(cost()),
		permission_requests: session_snapshot().permission_requests,
		questions: session_snapshot().questions,
		waits_for_sessions: 2,
		paused: Some(QueuePause::WokenTooOften),
		waiting_below: vec![session_identifier()],
	};

	let new = StartedEntry {
		session: SessionIdentifier::new("01JADE0NEW"),
		activity: None,
		since: None,
		last_turn: None,
		cost: None,
		permission_requests: Vec::new(),
		questions: Vec::new(),
		waits_for_sessions: 0,
		paused: None,
		waiting_below: Vec::new(),
	};

	return vec![entry, new];
}

/// The new content of a prompt that waits.
pub fn queued_contents() -> Vec<QueuedContent> {
	return vec![
		QueuedContent::Text(TextContent::new("List the folders")),
		QueuedContent::Image(QueuedImage { image: ImageIdentifier::new("image-0") }),
		QueuedContent::Unknown(unknown_variant("mention")),
	];
}

pub fn session() -> Session {
	return Session {
		identifier: session_identifier(),
		agent: AgentIdentifier::new("claude-code"),
		agent_session: Some(AgentSessionIdentifier::new("3f0c6a52")),
		project: Some(ProjectIdentifier::new("01JADE0PROJECT")),
		parent: Some(SessionIdentifier::new("01JADE0PARENT")),
		title: Some("List the files".to_owned()),
		state: SessionState::Working,
		waiting_for_person: true,
		settles_after_turn: true,
		queue_paused: true,
		woken_too_often: true,
		error: Some(session_error()),
		created_at: Timestamp(1_797_552_000_000),
		updated_at: Timestamp(1_797_552_060_000),
		lines_added: 86,
		lines_removed: 40,
		worktrees: session_worktrees(),
	};
}

/// A worktree of each state, and one that Jade did not make.
pub fn session_worktrees() -> Vec<SessionWorktree> {
	let worktree = |repository: &str, state: WorktreeState| {
		return SessionWorktree {
			repository: format!("/work/{repository}"),
			folder: format!("/work/Worktrees/{repository}/fix"),
			branch: Some("fix".to_owned()),
			made_by_jade: true,
			state,
			incomplete: false,
		};
	};

	return vec![
		worktree("host", WorktreeState::Making),
		SessionWorktree { incomplete: true, ..worktree("plugins", WorktreeState::Ready) },
		worktree("application", WorktreeState::Failed),
		SessionWorktree { branch: None, made_by_jade: false, ..worktree("nix", WorktreeState::Ready) },
		worktree("database", WorktreeState::Unknown("leaving".to_owned())),
	];
}

pub fn project_repositories() -> ProjectRepositories {
	let host = ProjectRepository {
		folder: "/work/host".to_owned(),
		branch: Some("main".to_owned()),
		has_project: true,
		worktrees_folder: "/work/Worktrees/host".to_owned(),
		worktrees: vec![
			RepositoryWorktree {
				folder: "/work/Worktrees/host/fix".to_owned(),
				branch: Some("fix".to_owned()),
				sessions: vec![session_identifier()],
			},
			RepositoryWorktree { folder: "/work/try".to_owned(), branch: None, sessions: Vec::new() },
		],
	};
	let nix = ProjectRepository {
		folder: "/work/nix".to_owned(),
		branch: None,
		has_project: false,
		worktrees_folder: "/work/Worktrees/nix".to_owned(),
		worktrees: Vec::new(),
	};

	return ProjectRepositories { repositories: vec![host, nix] };
}

/// A check with a reason of each kind.
pub fn worktree_check() -> WorktreeCheck {
	let hold = |kind: WorktreeHoldKind| return WorktreeHold { kind, count: None, paths: Vec::new(), problem: None };

	return WorktreeCheck {
		holds: vec![
			WorktreeHold { count: Some(30), paths: vec!["src/new.rs".to_owned()], ..hold(WorktreeHoldKind::Files) },
			WorktreeHold { count: Some(1), paths: vec![".env".to_owned()], ..hold(WorktreeHoldKind::IgnoredFiles) },
			WorktreeHold {
				count: Some(2),
				problem: Some("gh is not on the host's PATH".to_owned()),
				..hold(WorktreeHoldKind::Commits)
			},
			hold(WorktreeHoldKind::Nested),
			hold(WorktreeHoldKind::Unknown("locked".to_owned())),
		],
	};
}

pub fn worktree_choices() -> Vec<WorktreeChoice> {
	return vec![
		WorktreeChoice::New(NewWorktree { repository: "/work/host".to_owned(), branch: "fix".to_owned() }),
		WorktreeChoice::Existing(ExistingWorktree { folder: "/work/Worktrees/nix/fix".to_owned() }),
		WorktreeChoice::Unknown(unknown_variant("copy")),
	];
}

pub fn session_error() -> SessionError {
	return SessionError {
		message: "the agent ended with the exit code 1".to_owned(),
		standard_error: vec!["Error: the model is not available".to_owned()],
	};
}

pub fn sessions() -> Vec<Session> {
	let states = [
		SessionState::Working,
		SessionState::Active,
		SessionState::Settled,
		SessionState::Unknown("snoozed".to_owned()),
	];

	return states
		.into_iter()
		.enumerate()
		.map(|(index, state)| {
			return Session {
				identifier: SessionIdentifier::new(format!("session-{index}")),
				agent_session: None,
				parent: None,
				title: None,
				state,
				waiting_for_person: false,
				settles_after_turn: false,
				queue_paused: false,
				woken_too_often: false,
				error: None,
				worktrees: Vec::new(),
				..session()
			};
		})
		.collect();
}

pub fn message() -> TranscriptMessage {
	return TranscriptMessage {
		identifier: MessageIdentifier::new("message-1"),
		role: MessageRole::Assistant,
		content: content_blocks(),
		senders: message_senders(),
	};
}

/// A command with the words of the agent about it, and one that the host shortened.
pub fn commands() -> [ToolCallCommand; 2] {
	return [
		ToolCallCommand {
			text: "cd /work/jade\nls".to_owned(),
			description: Some("List the files".to_owned()),
			characters_left_out: None,
		},
		ToolCallCommand { text: "ls".to_owned(), description: None, characters_left_out: Some(9) },
	];
}

pub fn tool_calls() -> Vec<ToolCall> {
	let mut commands = commands().into_iter();

	let categories = [
		ToolCallCategory::Read,
		ToolCallCategory::Edit,
		ToolCallCategory::Delete,
		ToolCallCategory::Move,
		ToolCallCategory::Search,
		ToolCallCategory::Execute,
		ToolCallCategory::Think,
		ToolCallCategory::Fetch,
		ToolCallCategory::RunTools,
		ToolCallCategory::Other,
		ToolCallCategory::Unknown("browse".to_owned()),
	];

	let statuses = [
		ToolCallStatus::Pending,
		ToolCallStatus::Running,
		ToolCallStatus::Completed,
		ToolCallStatus::Failed,
		ToolCallStatus::Cancelled,
		ToolCallStatus::Unknown("paused".to_owned()),
	];

	return categories
		.into_iter()
		.zip(statuses.into_iter().cycle())
		.enumerate()
		.map(|(index, (category, status))| {
			return ToolCall {
				identifier: ToolCallIdentifier::new(format!("tool-call-{index}")),
				parent: (index == 1).then(|| return ToolCallIdentifier::new("tool-call-0")),
				title: "Run ls".to_owned(),
				command: commands.next(),
				category,
				status,
				content: vec![ContentBlock::Text(TextContent::new("Cargo.toml\nsrc"))],
				locations: vec!["/work/jade/Cargo.toml".to_owned()],
				started_session: (index == 2).then(|| return SessionIdentifier::new("01JADE0STARTED")),
			};
		})
		.collect();
}

pub fn diff() -> Diff {
	return Diff {
		identifier: DiffIdentifier::new("diff-1"),
		tool_call: Some(ToolCallIdentifier::new("tool-call-1")),
		path: "/work/jade/README.md".to_owned(),
		old_text: Some("Jade\n".to_owned()),
		new_text: "# Jade\n".to_owned(),
	};
}

pub fn plan() -> Plan {
	let priorities = [
		PlanEntryPriority::High,
		PlanEntryPriority::Medium,
		PlanEntryPriority::Low,
		PlanEntryPriority::Unknown("urgent".to_owned()),
	];

	let statuses = [
		PlanEntryStatus::Pending,
		PlanEntryStatus::Running,
		PlanEntryStatus::Completed,
		PlanEntryStatus::Unknown("skipped".to_owned()),
	];

	let entries = priorities
		.into_iter()
		.zip(statuses)
		.enumerate()
		.map(|(index, (priority, status))| {
			// One entry has no identifier, as an agent that does not name its steps leaves it.
			let identifier = (index > 0).then(|| return PlanEntryIdentifier::new(index.to_string()));

			return PlanEntry { identifier, content: "Read the files".to_owned(), priority, status };
		})
		.collect();

	return Plan { entries };
}

pub fn configuration_options() -> Vec<ConfigurationOption> {
	let model = ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new("model"),
		name: "Model".to_owned(),
		description: Some("The model of the session".to_owned()),
		category: ConfigurationOptionCategory::Model,
		control: ConfigurationOptionControl::Select(SelectControl {
			current_value: "sonnet".to_owned(),
			choices: vec![
				ConfigurationOptionChoice {
					value: "sonnet".to_owned(),
					name: "Sonnet".to_owned(),
					description: None,
					unrestricted: false,
					images: Some(image_support()),
				},
				ConfigurationOptionChoice {
					value: "opus".to_owned(),
					name: "Opus".to_owned(),
					description: Some("Slower".to_owned()),
					unrestricted: false,
					images: None,
				},
			],
		}),
	};

	let others = [
		(
			ConfigurationOptionCategory::Mode,
			ConfigurationOptionControl::Boolean(BooleanControl { current_value: true }),
		),
		(ConfigurationOptionCategory::ThinkingLevel, ConfigurationOptionControl::Unknown(unknown_variant("slider"))),
		(
			ConfigurationOptionCategory::Other,
			ConfigurationOptionControl::Boolean(BooleanControl { current_value: false }),
		),
		(
			ConfigurationOptionCategory::Unknown("theme".to_owned()),
			ConfigurationOptionControl::Boolean(BooleanControl { current_value: false }),
		),
	];

	let mut options = Vec::with_capacity(others.len() + 1);
	options.push(model);

	for (index, (category, control)) in others.into_iter().enumerate() {
		options.push(ConfigurationOption {
			identifier: ConfigurationOptionIdentifier::new(format!("option-{index}")),
			name: "Option".to_owned(),
			description: None,
			category,
			control,
		});
	}

	return options;
}

pub fn configuration_option_values() -> Vec<ConfigurationOptionValue> {
	return vec![
		ConfigurationOptionValue::Select(SelectValue { value: "opus".to_owned() }),
		ConfigurationOptionValue::Boolean(BooleanValue { value: true }),
		ConfigurationOptionValue::Unknown(unknown_variant("number")),
	];
}

pub fn slash_commands() -> Vec<SlashCommand> {
	return vec![
		SlashCommand {
			name: "review".to_owned(),
			description: "Review the changes".to_owned(),
			input_hint: Some("the branch".to_owned()),
		},
		SlashCommand { name: "compact".to_owned(), description: "Compact the context".to_owned(), input_hint: None },
	];
}

pub fn usage() -> Usage {
	return Usage {
		used_tokens: Some(52_000),
		context_window: Some(200_000),
		cost: Some(Cost { amount: 0.42, currency: "USD".to_owned() }),
		parts: context_parts(),
	};
}

/// A part of each kind, which add up to the tokens of [`usage`].
pub fn context_parts() -> Vec<ContextPart> {
	let part = |kind: ContextPartKind, tokens: u64| return ContextPart { kind, name: None, tokens, estimated: true };
	let named = |kind: ContextPartKind, name: &str, tokens: u64| {
		return ContextPart { kind, name: Some(name.to_owned()), tokens, estimated: false };
	};

	return vec![
		part(ContextPartKind::SystemPrompt, 3_000),
		part(ContextPartKind::SystemTools, 9_000),
		part(ContextPartKind::McpTools, 1_000),
		part(ContextPartKind::ProjectInstructions, 2_000),
		part(ContextPartKind::Skills, 1_500),
		part(ContextPartKind::Messages, 11_500),
		part(ContextPartKind::ToolUses, 23_000),
		named(ContextPartKind::Other, "Custom agents", 600),
		named(ContextPartKind::Unknown("memories".to_owned()), "Memories", 400),
	];
}

/// The times of a turn that worked for 72 seconds, and of the turn that runs.
pub fn turn_times() -> Vec<TurnTimes> {
	return vec![
		TurnTimes {
			prompt: MessageIdentifier::new("message-0"),
			started_at: Timestamp(1_797_552_000_000),
			ended_at: Some(Timestamp(1_797_552_072_000)),
			stop_reason: Some(StopReason::TurnEnded),
		},
		TurnTimes {
			prompt: MessageIdentifier::new("message-2"),
			started_at: Timestamp(1_797_552_080_000),
			ended_at: None,
			stop_reason: None,
		},
	];
}

pub fn stop_reasons() -> Vec<StopReason> {
	return vec![
		StopReason::TurnEnded,
		StopReason::LimitReached,
		StopReason::Refused,
		StopReason::Cancelled,
		StopReason::AgentExited,
		StopReason::HostStopped,
		StopReason::Unknown("error".to_owned()),
	];
}

/// A change in each scope, with and without its old text, and every other content of a permission request, whole and
/// shortened.
pub fn permission_contents() -> Vec<PermissionContent> {
	let change = |old_text: Option<&str>, scope, characters_left_out| {
		return PermissionContent::Change(ProposedChange {
			path: "/work/jade/notes.txt".to_owned(),
			old_text: old_text.map(str::to_owned),
			new_text: "two\n".to_owned(),
			scope,
			characters_left_out,
		});
	};

	return vec![
		change(Some("one\n"), ChangeScope::OnePlace, None),
		change(Some("one\n"), ChangeScope::EveryPlace, Some(12)),
		change(None, ChangeScope::WholeFile, None),
		change(None, ChangeScope::Unknown("lines".to_owned()), None),
		PermissionContent::Plan(ProposedText { text: "1. **Read** the file".to_owned(), characters_left_out: None }),
		PermissionContent::Arguments(ProposedText {
			text: "{ \"title\": \"T".to_owned(),
			characters_left_out: Some(9),
		}),
		PermissionContent::Unknown(unknown_variant("table")),
	];
}

pub fn permission_requests() -> Vec<PermissionRequest> {
	let kinds = [
		PermissionOptionKind::AllowOnce,
		PermissionOptionKind::AllowAlways,
		PermissionOptionKind::RejectOnce,
		PermissionOptionKind::RejectAlways,
		PermissionOptionKind::Unknown("allowForSession".to_owned()),
	];

	let options: Vec<PermissionOption> = kinds
		.into_iter()
		.enumerate()
		.map(|(index, kind)| {
			return PermissionOption {
				identifier: PermissionOptionIdentifier::new(format!("option-{index}")),
				name: "Allow".to_owned(),
				kind,
				characters_left_out: (index == 1).then_some(7),
			};
		})
		.collect();

	let answerer = Answerer { name: Some("Phone".to_owned()) };

	let statuses = [
		(PermissionRequestStatus::Pending, None, None),
		(PermissionRequestStatus::Answered, Some(PermissionOptionIdentifier::new("option-0")), Some(answerer)),
		(PermissionRequestStatus::Cancelled, None, None),
		(PermissionRequestStatus::Unknown("expired".to_owned()), None, None),
	];

	return statuses
		.into_iter()
		.enumerate()
		.map(|(index, (status, selected_option, answered_by))| {
			let is_pending = status == PermissionRequestStatus::Pending;

			return PermissionRequest {
				identifier: PermissionRequestIdentifier::new(format!("request-{index}")),
				tool_call: Some(ToolCallIdentifier::new("tool-call-0")),
				title: "Run ls".to_owned(),
				detail: is_pending.then(|| return "Lists the files".to_owned()),
				characters_left_out: is_pending.then_some(4),
				content: is_pending.then(permission_contents).unwrap_or_default(),
				options: options.clone(),
				status,
				selected_option,
				answered_by,
			};
		})
		.collect();
}

pub fn question_answers() -> Vec<QuestionAnswer> {
	return vec![
		QuestionAnswer::Choice(ChoiceAnswer { options: vec![QuestionOptionIdentifier::new("yes")], text: None }),
		QuestionAnswer::Choice(ChoiceAnswer { options: Vec::new(), text: Some("Only the tests".to_owned()) }),
		QuestionAnswer::Confirmation(ConfirmationAnswer { confirmed: true }),
		QuestionAnswer::Text(TextAnswer { text: "Use tabs".to_owned() }),
		QuestionAnswer::Dismissed(DismissedAnswer {}),
		QuestionAnswer::Unknown(unknown_variant("file")),
	];
}

pub fn questions() -> Vec<Question> {
	let inputs = [
		QuestionInput::Choice(ChoiceInput {
			options: vec![
				QuestionOption {
					identifier: QuestionOptionIdentifier::new("yes"),
					label: "Yes".to_owned(),
					description: None,
					characters_left_out: None,
				},
				QuestionOption {
					identifier: QuestionOptionIdentifier::new("no"),
					label: "No".to_owned(),
					description: Some("Stop here".to_owned()),
					characters_left_out: Some(6),
				},
			],
			multiple: false,
			takes_text: true,
		}),
		QuestionInput::Confirmation(ConfirmationInput {}),
		QuestionInput::Text(TextInput {
			multiline: true,
			placeholder: Some("Your notes".to_owned()),
			initial_text: Some("- ".to_owned()),
		}),
		QuestionInput::Unknown(unknown_variant("date")),
	];

	// A client that gave no name answers as an answerer with no name.
	let statuses = [
		(QuestionStatus::Pending, None, None),
		(QuestionStatus::Answered, question_answers().into_iter().next(), Some(Answerer { name: None })),
		(QuestionStatus::Cancelled, None, None),
		(QuestionStatus::Unknown("expired".to_owned()), None, None),
	];

	return inputs
		.into_iter()
		.zip(statuses)
		.enumerate()
		.map(|(index, (input, (status, answer, answered_by)))| {
			return Question {
				identifier: QuestionIdentifier::new(format!("question-{index}")),
				title: "Go on?".to_owned(),
				detail: Some("The agent asks before it deletes files.".to_owned()),
				characters_left_out: (index == 0).then_some(5),
				input,
				status,
				answer,
				answered_by,
			};
		})
		.collect();
}

pub fn agents() -> Vec<Agent> {
	let states = [
		AgentState::Installed,
		AgentState::Missing,
		AgentState::SignInRequired,
		AgentState::VersionUnsupported,
		AgentState::PluginOff,
		AgentState::Unknown("paused".to_owned()),
	];

	let icons =
		[Some(Icon::Svg(SvgIcon { document: "<svg/>".to_owned() })), None, Some(Icon::Unknown(unknown_variant("png")))];

	return states
		.into_iter()
		.zip(icons.into_iter().cycle())
		.enumerate()
		.map(|(index, (state, icon))| {
			let missing = state == AgentState::Missing;
			let installed = state == AgentState::Installed;
			let mut searched_path = Vec::new();

			if missing {
				searched_path.extend(["/usr/bin".to_owned(), "/opt/homebrew/bin".to_owned()]);
			}

			return Agent {
				identifier: AgentIdentifier::new(format!("agent-{index}")),
				name: "Claude Code".to_owned(),
				plugin: PluginIdentifier::new("claude-code"),
				icon,
				state,
				version: (!missing).then(|| "2.1.332".to_owned()),
				hint: missing.then(|| "Install it with npm".to_owned()),
				searched_path,
				models: installed.then(agent_models).unwrap_or_default(),
				modes: installed.then(agent_modes).unwrap_or_default(),
				default_mode: installed.then(|| return "plan".to_owned()),
			};
		})
		.collect();
}

/// A model with a description, efforts, a default effort and images, and one with none of them.
pub fn agent_models() -> Vec<AgentModel> {
	let effort = |value: &str, name: &str| {
		return ConfigurationOptionChoice {
			value: value.to_owned(),
			name: name.to_owned(),
			description: None,
			unrestricted: false,
			images: None,
		};
	};

	return vec![
		AgentModel {
			value: "opus".to_owned(),
			name: "Opus".to_owned(),
			description: Some("Opus 5.5 · Best for everyday, complex tasks".to_owned()),
			efforts: vec![effort("low", "Low"), effort("high", "High")],
			default_effort: Some("high".to_owned()),
			images: Some(image_support()),
		},
		AgentModel {
			value: "local".to_owned(),
			name: "Local".to_owned(),
			description: None,
			efforts: Vec::new(),
			default_effort: None,
			images: None,
		},
	];
}

/// A mode that asks, and one in which the agent does everything without asking.
pub fn agent_modes() -> Vec<ConfigurationOptionChoice> {
	return vec![
		ConfigurationOptionChoice {
			value: "plan".to_owned(),
			name: "Plan".to_owned(),
			description: Some("Plans and changes nothing.".to_owned()),
			unrestricted: false,
			images: None,
		},
		ConfigurationOptionChoice {
			value: "bypassPermissions".to_owned(),
			name: "Bypass permissions".to_owned(),
			description: None,
			unrestricted: true,
			images: None,
		},
	];
}

pub fn project() -> Project {
	return Project {
		identifier: ProjectIdentifier::new("01JADE0PROJECT"),
		name: "jade".to_owned(),
		folder: "/work/jade".to_owned(),
		folder_exists: true,
		icon: Some("square-pen".to_owned()),
		color: Some("violet".to_owned()),
		worktrees: ProjectWorktrees {
			new_worktree: true,
			create_command: Some("git twig new -b \"$JADE_BRANCH\" \"$JADE_WORKTREE\"".to_owned()),
			remove_command: None,
		},
	};
}

/// The settings of a plugin: one setting of each control, with every source,
/// and a control and a source that this version does not know.
pub fn plugin_settings() -> PluginSettings {
	let controls = [
		SettingControl::Text(TextSettingControl {
			value: "safe".to_owned(),
			default: "fast".to_owned(),
			choices: vec![
				SettingChoice { value: "fast".to_owned(), label: "Fast".to_owned() },
				SettingChoice { value: "safe".to_owned(), label: "Safe".to_owned() },
			],
		}),
		SettingControl::Text(TextSettingControl {
			value: "/opt/pi/bin/pi".to_owned(),
			default: "pi".to_owned(),
			choices: Vec::new(),
		}),
		SettingControl::Number(NumberSettingControl { value: 0.5, default: 1.0, minimum: Some(0.0), maximum: None }),
		SettingControl::Integer(IntegerSettingControl { value: 3, default: 1, minimum: Some(1), maximum: Some(10) }),
		SettingControl::Boolean(BooleanSettingControl { value: true, default: false }),
		SettingControl::Arguments(ArgumentsSettingControl { value: vec!["--verbose".to_owned()] }),
		SettingControl::Variables(VariablesSettingControl {
			value: BTreeMap::from([("JADE_PROOF".to_owned(), "1".to_owned())]),
		}),
		SettingControl::Unknown(unknown_variant("colour")),
	];

	let sources = [
		SettingSource::Default,
		SettingSource::Client,
		SettingSource::File,
		SettingSource::Unknown("project".to_owned()),
	];

	let settings = controls
		.into_iter()
		.zip(sources.into_iter().cycle())
		.enumerate()
		.map(|(index, (control, source))| {
			let file = source == SettingSource::File;

			return Setting {
				key: format!("setting-{index}"),
				title: "Mode".to_owned(),
				description: file.then(|| "How the agent works.".to_owned()),
				source,
				control,
				problem: file.then(|| "expected a text, found a integer".to_owned()),
			};
		})
		.collect();

	return PluginSettings {
		plugin: PluginIdentifier::new("pi"),
		version: "0.1.0".to_owned(),
		built_in: true,
		settings,
		switch: Some(SwitchState { enabled: false, source: SettingSource::Client }),
	};
}

/// One value of each type of setting, and one of a type this version does not
/// know.
pub fn setting_values() -> Vec<SettingValue> {
	return vec![
		SettingValue::Text(TextSettingValue { value: "safe".to_owned() }),
		SettingValue::Number(NumberSettingValue { value: 0.5 }),
		SettingValue::Integer(IntegerSettingValue { value: 3 }),
		SettingValue::Boolean(BooleanSettingValue { value: true }),
		SettingValue::Arguments(ArgumentsSettingValue { value: vec!["--verbose".to_owned()] }),
		SettingValue::Variables(VariablesSettingValue {
			value: BTreeMap::from([("JADE_PROOF".to_owned(), "1".to_owned())]),
		}),
		SettingValue::Unknown(unknown_variant("colour")),
	];
}

pub fn session_snapshot() -> SessionSnapshot {
	let mut transcript = vec![TranscriptEntry::Message(message())];
	transcript.extend(tool_calls().into_iter().map(TranscriptEntry::ToolCall));
	transcript.push(TranscriptEntry::Diff(diff()));
	transcript.push(TranscriptEntry::Unknown(unknown_variant("terminal")));

	return SessionSnapshot {
		details: session(),
		transcript,
		plan: plan(),
		configuration_options: configuration_options(),
		slash_commands: slash_commands(),
		usage: usage(),
		turn: Turn { state: TurnState::WaitingForAnswer, stop_reason: None },
		turn_times: turn_times(),
		permission_requests: permission_requests(),
		questions: questions(),
		queue: prompt_queue(),
	};
}

/// Updates of the details of a session, with every field and with few.
fn session_details_updates() -> Vec<Update> {
	let session = session_identifier;

	return vec![
		Update::SessionDetails(SessionDetailsUpdate {
			session: session(),
			agent_session: Some(AgentSessionIdentifier::new("3f0c6a52")),
			title: Some("Renamed".to_owned()),
			state: Some(SessionState::Active),
			waiting_for_person: Some(false),
			settles_after_turn: Some(true),
			queue_paused: Some(false),
			woken_too_often: Some(false),
			error: Some(None),
			updated_at: Some(Timestamp(1_797_552_120_000)),
			lines_added: Some(90),
			lines_removed: Some(41),
			worktrees: Some(session_worktrees()),
		}),
		Update::SessionDetails(SessionDetailsUpdate {
			session: session(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			queue_paused: None,
			woken_too_often: None,
			error: Some(Some(session_error())),
			updated_at: None,
			lines_added: None,
			lines_removed: None,
			worktrees: None,
		}),
		Update::SessionDetails(SessionDetailsUpdate {
			session: session(),
			agent_session: None,
			title: None,
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			queue_paused: None,
			woken_too_often: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
			worktrees: None,
		}),
	];
}

/// Updates of the parts of a session that have no list of samples of their
/// own.
fn session_part_updates() -> Vec<Update> {
	let session = session_identifier;

	return vec![
		Update::SessionMessage(MessageUpdate {
			session: session(),
			message: MessageIdentifier::new("message-0"),
			role: MessageRole::User,
			content: Some(vec![ContentBlock::Text(TextContent::new("List the files"))]),
			senders: message_senders(),
		}),
		Update::SessionMessage(MessageUpdate {
			session: session(),
			message: MessageIdentifier::new("message-0"),
			role: MessageRole::Unknown("system".to_owned()),
			content: None,
			senders: Vec::new(),
		}),
		Update::SessionMessageChunk(MessageChunk {
			session: session(),
			message: MessageIdentifier::new("message-1"),
			role: MessageRole::Assistant,
			content: ContentBlock::Text(TextContent::new("Here")),
		}),
		Update::SessionToolCall(ToolCallUpdate {
			session: session(),
			tool_call: ToolCallIdentifier::new("tool-call-0"),
			parent: Some(ToolCallIdentifier::new("tool-call-2")),
			title: Some("Run ls".to_owned()),
			command: commands().into_iter().next(),
			category: Some(ToolCallCategory::Execute),
			status: Some(ToolCallStatus::Running),
			content: Some(content_blocks()),
			locations: Some(vec!["/work/jade".to_owned()]),
			started_session: Some(SessionIdentifier::new("01JADE0STARTED")),
		}),
		Update::SessionToolCall(ToolCallUpdate {
			session: session(),
			tool_call: ToolCallIdentifier::new("tool-call-0"),
			parent: None,
			title: None,
			command: None,
			category: None,
			status: Some(ToolCallStatus::Completed),
			content: None,
			locations: None,
			started_session: None,
		}),
		Update::SessionDiff(DiffUpdate {
			session: session(),
			diff: DiffIdentifier::new("diff-1"),
			tool_call: None,
			path: "/work/jade/NEW.md".to_owned(),
			old_text: None,
			new_text: "New file\n".to_owned(),
		}),
		Update::SessionPlan(PlanUpdate { session: session(), entries: plan().entries }),
		Update::SessionConfigurationOptions(ConfigurationOptionsUpdate {
			session: session(),
			configuration_options: configuration_options(),
		}),
		Update::SessionSlashCommands(SlashCommandsUpdate { session: session(), slash_commands: slash_commands() }),
		Update::SessionUsage(UsageUpdate { session: session(), usage: usage() }),
		Update::SessionUsage(UsageUpdate { session: session(), usage: Usage::default() }),
		Update::SessionTurn(TurnUpdate {
			session: session(),
			state: TurnState::Running,
			stop_reason: None,
			times: turn_times().pop(),
		}),
		Update::SessionTurn(TurnUpdate {
			session: session(),
			state: TurnState::Unknown("paused".to_owned()),
			stop_reason: None,
			times: None,
		}),
	];
}

/// One update of every kind, and one of a kind this version does not know.
pub fn updates() -> Vec<Update> {
	let session = session_identifier;
	let mut updates = session_details_updates();
	updates.extend(session_part_updates());

	updates.extend(stop_reasons().into_iter().map(|stop_reason| {
		return Update::SessionTurn(TurnUpdate {
			session: session(),
			state: TurnState::Idle,
			stop_reason: Some(stop_reason),
			times: turn_times().into_iter().next(),
		});
	}));

	updates.extend(permission_requests().into_iter().map(|request| {
		return Update::SessionPermissionRequest(PermissionRequestUpdate {
			session: session(),
			request: request.identifier,
			tool_call: request.tool_call,
			title: request.title,
			detail: request.detail,
			characters_left_out: request.characters_left_out,
			content: request.content,
			options: request.options,
			status: request.status,
			selected_option: request.selected_option,
			answered_by: request.answered_by,
		});
	}));

	updates.extend(questions().into_iter().map(|question| {
		return Update::SessionQuestion(QuestionUpdate {
			session: session(),
			question: question.identifier,
			title: question.title,
			detail: question.detail,
			characters_left_out: question.characters_left_out,
			input: question.input,
			status: question.status,
			answer: question.answer,
			answered_by: question.answered_by,
		});
	}));

	updates.extend(prompt_queue().prompts.into_iter().map(|prompt| {
		return Update::SessionQueuedPrompt(QueuedPromptUpdate {
			session: session(),
			message: prompt.message,
			content: prompt.content,
			senders: prompt.senders,
		});
	}));

	updates.extend(queue_pauses().into_iter().map(Some).chain([None]).map(|paused| {
		let prompts = vec![MessageIdentifier::new("message-4"), MessageIdentifier::new("message-3")];

		let reports = vec![SessionIdentifier::new("01JADE0STARTED")];

		return Update::SessionQueue(QueueUpdate { session: session(), prompts, reports, paused, wakes: Some(50) });
	}));

	updates.extend(started_entries().into_iter().map(Update::StartedSession));
	updates.extend([
		Update::SessionSnapshot(Box::new(session_snapshot())),
		Update::StartedSnapshot(StartedSnapshot { sessions: started_entries(), total: vec![cost()] }),
		Update::StartedSessionRemoved(SessionRemoved { session: session() }),
		Update::StartedTotal(StartedTotal { total: vec![cost()] }),
		Update::IndexSession(self::session()),
		Update::IndexSessionRemoved(SessionRemoved { session: session() }),
		Update::IndexSnapshot(IndexSnapshot { sessions: sessions() }),
		Update::AgentsSnapshot(AgentsSnapshot { agents: agents() }),
		Update::Project(project()),
		Update::Project(Project { folder_exists: false, icon: None, color: None, ..project() }),
		Update::ProjectRemoved(ProjectRemoved { project: project().identifier }),
		Update::ProjectsSnapshot(ProjectsSnapshot { projects: vec![project()] }),
		Update::SettingsPlugin(plugin_settings()),
		Update::SettingsHost(plugin_settings()),
		Update::SettingsSnapshot(SettingsSnapshot { plugins: vec![plugin_settings()], host: Some(plugin_settings()) }),
		Update::ViewsMarks(session_marks()),
		Update::ViewsMarks(SessionMarks { marks: None, ..session_marks() }),
		Update::ViewsSnapshot(ViewsSnapshot { views: vec![view()], marks: vec![session_marks()] }),
		Update::ChangesSnapshot(ChangesSnapshot::default()),
		Update::ChangesSnapshot(ChangesSnapshot {
			repositories: Some(changed_repositories().to_vec()),
			problem: Some("git is not there".to_owned()),
		}),
		Update::Unknown(unknown_variant("session/terminal")),
	]);

	updates.extend(agents().into_iter().map(Update::Agent));

	return updates;
}

fn view() -> View {
	return View {
		plugin: PluginIdentifier::new("git"),
		kind: ViewKind::Changes,
		name: "Changes".to_owned(),
		icon: agents().into_iter().find_map(|agent| return agent.icon),
	};
}

fn session_marks() -> SessionMarks {
	return SessionMarks {
		plugin: PluginIdentifier::new("git"),
		session: session_identifier(),
		marks: Some(ChangeMarks {
			lines_added: 576,
			lines_removed: 13,
			branch: Some("T-0234-copy-before-migration".to_owned()),
			worktrees: 1,
		}),
	};
}

/// A worktree that a session has for itself, and a folder that it shares.
pub fn changed_repositories() -> [ChangedRepository; 2] {
	let file = |path: &str, change: FileChange| {
		return ChangedFile {
			path: path.to_owned(),
			old_path: None,
			change,
			lines_added: 23,
			lines_removed: 1,
			binary: false,
		};
	};

	let renamed = ChangedFile { old_path: Some("old.md".to_owned()), ..file("new.md", FileChange::Renamed) };
	let binary = ChangedFile { binary: true, lines_added: 0, ..file("icon.png", FileChange::Added) };
	let files = |files: Vec<ChangedFile>| {
		return ChangedFiles { files, count: 2000, lines_added: 90_000, lines_removed: 4 };
	};

	return [
		ChangedRepository {
			folder: "/worktrees/Host/T-0234-copy-before-migration".to_owned(),
			name: "Host".to_owned(),
			branch: Some("T-0234-copy-before-migration".to_owned()),
			is_worktree: true,
			compared_with: "main".to_owned(),
			edited: files(vec![file("README.md", FileChange::Modified), renamed, binary]),
			others: None,
		},
		ChangedRepository {
			folder: "/Jade/Database".to_owned(),
			name: "Database".to_owned(),
			branch: None,
			is_worktree: false,
			compared_with: "HEAD".to_owned(),
			edited: ChangedFiles::default(),
			others: Some(files(vec![file("log.md", FileChange::Deleted)])),
		},
	];
}
