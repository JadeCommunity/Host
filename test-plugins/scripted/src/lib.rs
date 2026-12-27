//! A plugin for the tests of the driver runtime in `jade-host`. It drives the
//! scripted agent of `test-plugins/scripted-agent`, and both speak a protocol
//! made for the tests: one JSON object on each line, whose `type` says what it
//! is.
//!
//! The plugin writes to the agent:
//!
//! - `{"type":"start","plan":…}` when the session starts, with the plan that
//!   the host gave, as JSON, a member `model`, `{"model":…,"effort":…}`, when
//!   the person picked a model, and a member `mode` when they picked a mode;
//! - `{"type":"prompt","text":…}` for a prompt, with the texts of its blocks,
//!   and a member `content` with the blocks as they came when one is an image;
//! - `{"type":"cancel"}` to cancel the turn;
//! - `{"type":"configure","option":…,"value":…}` to change an option;
//! - `{"type":"answer","request":…,"option":…}` for the answer to a
//!   permission request;
//! - `{"type":"answer","question":…,"answer":…}` for the answer to a
//!   question, with the JSON of the answer.
//!
//! `start` adds the arguments `--resume` and the agent's session when the
//! session resumes. The agent's lines become actions:
//!
//! - `{"type":"session","identifier":…}` gives the agent's session;
//! - `{"type":"title","title":…}` gives the title of the session;
//! - `{"type":"resumed","identifier":…}` adds the message `resumed`;
//! - `{"type":"text","text":…}` adds the text to the reply of the turn, a
//!   message that grows under the same identifier;
//! - `{"type":"done","reason":…}` ends the turn, with the reason when there is one;
//! - `{"type":"plan","entries":…}` gives the plan, with the entries of a `Plan`;
//! - `{"type":"options","model":…}` gives the option `model`, `small` or `large`.
//!   The member `images`, an `ImageSupport`, says which images `large` takes;
//! - `{"type":"update","update":…}` gives the update of the session as it is, with
//!   the session of the call;
//! - `{"type":"image"}` adds a message with an image, which the host refuses;
//! - `{"type":"ask"}` asks for permission, with the request `request` and its
//!   option `allow`. The members `detail` and `content`, and `options` in the
//!   place of that one, go into the request as they are;
//! - `{"type":"question"}` asks the question `question`, a choice of one
//!   of the options `yes` and `no`, or of both when `multiple` is true. It takes
//!   a text of the person when `takesText` is true;
//! - `{"type":"signIn","hint":…}` says that the agent needs a sign-in;
//! - `{"type":"stop"}` stops the agent;
//! - `{"type":"trap"}` panics.
//!
//! When the agent ends during a turn, the plugin ends the turn with the stop
//! reason `agentExited`, as the drivers of Claude Code and Pi do. Then it adds
//! the message `exit`, which says how the agent ended.
//!
//! Detection answers by the identifier of the agent: `old` has a version that
//! the plugin does not support, `signed-out` needs a sign-in, `slow-detection`
//! waits for an hour, and any other agent is at version 1.0.0, signed in and
//! supported.
//!
//! A listing writes `{"type":"models"}` to the agent, and the agent's line
//! `{"type":"models",…}` gives what it offers, with the members of an
//! `AgentOffer`. For the line `{"type":"more","ask":…}`, the plugin writes one of
//! that type to the agent. For the agent `slow-listing`, `list-models` waits for an
//! hour.

use bindings::exports::jade::host::agents;
use bindings::exports::jade::host::driver::Action;
use bindings::exports::jade::host::driver::Command;
use bindings::exports::jade::host::driver::Guest;
use bindings::exports::jade::host::driver::Launch;
use bindings::exports::jade::host::driver::Listing;
use bindings::exports::jade::host::driver::ListingAnswer;
use bindings::exports::jade::host::driver::SessionStart;
use bindings::jade::host::settings::Setting;
use jade_protocol::AgentOffer;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::ChoiceInput;
use jade_protocol::ConfigurationOption;
use jade_protocol::ConfigurationOptionCategory;
use jade_protocol::ConfigurationOptionChoice;
use jade_protocol::ConfigurationOptionControl;
use jade_protocol::ConfigurationOptionIdentifier;
use jade_protocol::ConfigurationOptionsUpdate;
use jade_protocol::ContentBlock;
use jade_protocol::ImageContent;
use jade_protocol::ImageIdentifier;
use jade_protocol::ImageMediaType;
use jade_protocol::ImageSupport;
use jade_protocol::MessageIdentifier;
use jade_protocol::MessageRole;
use jade_protocol::MessageUpdate;
use jade_protocol::PermissionContent;
use jade_protocol::PermissionOption;
use jade_protocol::PermissionOptionIdentifier;
use jade_protocol::PermissionOptionKind;
use jade_protocol::PermissionRequest;
use jade_protocol::PermissionRequestIdentifier;
use jade_protocol::PermissionRequestStatus;
use jade_protocol::PlanEntry;
use jade_protocol::PlanUpdate;
use jade_protocol::PromptContent;
use jade_protocol::Question;
use jade_protocol::QuestionIdentifier;
use jade_protocol::QuestionInput;
use jade_protocol::QuestionOption;
use jade_protocol::QuestionOptionIdentifier;
use jade_protocol::QuestionStatus;
use jade_protocol::SelectControl;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::SessionIdentifier;
use jade_protocol::StopReason;
use jade_protocol::TextContent;
use jade_protocol::Update;
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::thread;
use std::time::Duration;

/// Bindings generated from `wit/host.wit`, for the `driver-entry` world.
// wit-bindgen generates `unsafe` glue that the component model needs, and a
// `Vec::from_raw_parts` call that clippy flags. Both stay inside this module.
#[allow(unsafe_code, clippy::same_length_and_capacity)]
pub mod bindings {
	wit_bindgen::generate!({
		path: "../../wit",
		world: "driver-entry",
		pub_export_macro: true,
	});
}

/// A line of the agent.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Output {
	Session { identifier: String },
	Title { title: String },
	Resumed { identifier: String },
	Text { text: String },
	Done { reason: Option<StopReason> },
	Plan { entries: Vec<PlanEntry> },
	Options { model: String, images: Option<ImageSupport> },
	Update { update: serde_json::Value },
	Image,
	Ask(AskedPermission),
	Question(AskedChoice),
	SignIn { hint: String },
	Stop,
	Trap,
	Models(AgentOffer),
	More { ask: String },
}

/// What an `ask` line says about its request.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AskedPermission {
	detail: Option<String>,
	content: Vec<PermissionContent>,

	/// The answers on offer, instead of one that allows.
	options: Option<Vec<PermissionOption>>,
}

/// What the choice of a `question` line lets the person do.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AskedChoice {
	/// Whether the person can pick both options.
	multiple: bool,

	/// Whether the person can write an answer.
	takes_text: bool,
}

/// What the plugin keeps for a session between calls.
#[derive(Default)]
struct State {
	/// How many turns ended, which names the reply of the next one.
	turns: u32,

	/// The text of the reply of the running turn.
	reply: String,

	/// Whether a prompt started a turn that the agent has not ended.
	running: bool,
}

thread_local! {
	/// The sessions that run. The instance keeps them between calls.
	static SESSIONS: RefCell<BTreeMap<String, State>> = const { RefCell::new(BTreeMap::new()) };
}

struct Plugin;

impl agents::Guest for Plugin {
	fn detect(agent: String, _settings: Vec<Setting>) -> agents::Status {
		return match agent.as_str() {
			"old" => agents::Status {
				version: Some("0.1.0".to_owned()),
				sign_in: agents::SignIn::Unknown,
				support: agents::Support::Unsupported("Update the agent to 1.0.0 or later.".to_owned()),
			},
			"signed-out" => agents::Status {
				version: Some("1.0.0".to_owned()),
				sign_in: agents::SignIn::Required("Sign in with `scripted login`.".to_owned()),
				support: agents::Support::Supported,
			},
			"slow-detection" => {
				thread::sleep(Duration::from_hours(1));

				agents::Status { version: None, sign_in: agents::SignIn::Unknown, support: agents::Support::Supported }
			}
			_ => agents::Status {
				version: Some("1.0.0".to_owned()),
				sign_in: agents::SignIn::SignedIn,
				support: agents::Support::Supported,
			},
		};
	}
}

impl Guest for Plugin {
	fn start(session: SessionStart) -> Launch {
		SESSIONS.with_borrow_mut(|sessions| return sessions.insert(session.session.clone(), State::default()));

		let plan: serde_json::Value = serde_json::from_str(&session.plan).unwrap_or_default();
		let arguments = session
			.agent_session
			.map_or_default(|agent_session| return vec!["--resume".to_owned(), agent_session]);

		let mut start = json!({ "type": "start", "plan": plan });

		if let Some(choice) = session.model {
			start["model"] = json!({ "model": choice.model, "effort": choice.effort });
		}

		if let Some(mode) = session.mode {
			start["mode"] = json!(mode);
		}

		return Launch { arguments, environment: Vec::new(), actions: vec![write(&start)] };
	}

	fn on_output(session: String, line: String) -> Vec<Action> {
		let Ok(output) = serde_json::from_str::<Output>(&line) else {
			return Vec::new();
		};

		return SESSIONS.with_borrow_mut(|sessions| {
			let Some(state) = sessions.get_mut(&session) else {
				return Vec::new();
			};

			return translate(&session, state, output);
		});
	}

	fn on_command(session: String, command: Command) -> Vec<Action> {
		return match command {
			Command::Prompt(prompt) => {
				SESSIONS.with_borrow_mut(|sessions| {
					if let Some(state) = sessions.get_mut(&session) {
						state.running = true;
					}
				});

				let prompt: Vec<PromptContent> = serde_json::from_str(&prompt).unwrap_or_default();
				let text: Vec<&str> = prompt
					.iter()
					.filter_map(|block| {
						return match block {
							PromptContent::Text(text) => Some(text.text.as_str()),
							PromptContent::Image(_) | PromptContent::Unknown(_) => None,
						};
					})
					.collect();

				let mut line = json!({ "type": "prompt", "text": text.join("\n") });

				if prompt.iter().any(|block| return matches!(block, PromptContent::Image(_))) {
					line["content"] = json!(prompt);
				}

				vec![write(&line)]
			}
			Command::Cancel => vec![write(&json!({ "type": "cancel" }))],
			Command::ChangeConfiguration(change) => {
				let value: serde_json::Value = serde_json::from_str(&change.value).unwrap_or_default();

				vec![write(&json!({ "type": "configure", "option": change.option, "value": value }))]
			}
			Command::AnswerPermission(answer) => {
				vec![write(&json!({ "type": "answer", "request": answer.request, "option": answer.option }))]
			}
			Command::AnswerQuestion(answer) => {
				let value: serde_json::Value = serde_json::from_str(&answer.answer).unwrap_or_default();

				vec![write(&json!({ "type": "answer", "question": answer.question, "answer": value }))]
			}
		};
	}

	fn on_exit(session: String, code: Option<i32>) -> Vec<Action> {
		let state = SESSIONS.with_borrow_mut(|sessions| return sessions.remove(&session));
		let running = state.is_some_and(|state| return state.running);

		let how = code.map_or_else(|| return "a signal".to_owned(), |code| return format!("the code {code}"));
		let exit = message(&session, "exit", &format!("the agent exited with {how}"));

		if running {
			return vec![Action::EndTurn(Some(to_json(&StopReason::AgentExited))), exit];
		}

		return vec![exit];
	}

	fn list_models(agent: String, _settings: Vec<Setting>) -> Listing {
		if agent == "slow-listing" {
			thread::sleep(Duration::from_hours(1));
		}

		let input = format!("{}\n", json!({ "type": "models" })).into_bytes();

		return Listing { arguments: Vec::new(), environment: Vec::new(), input };
	}

	fn on_listing_output(_agent: String, line: String) -> Option<ListingAnswer> {
		return match serde_json::from_str(&line).ok()? {
			Output::Models(offer) => Some(ListingAnswer::Offer(to_json(&offer))),
			Output::More { ask } => Some(ListingAnswer::Write(format!("{}\n", json!({ "type": ask })).into_bytes())),
			_ => None,
		};
	}
}

fn translate(session: &str, state: &mut State, output: Output) -> Vec<Action> {
	let identifier = || return SessionIdentifier::new(session);

	return match output {
		Output::Session { identifier: agent_session } => {
			vec![details(session, Some(AgentSessionIdentifier::new(agent_session)), None)]
		}
		Output::Title { title } => vec![details(session, None, Some(title))],
		Output::Resumed { identifier: agent_session } => {
			vec![message(session, "resumed", &format!("resumed {agent_session}"))]
		}
		Output::Text { text } => {
			state.reply.push_str(&text);

			vec![message(session, &format!("reply-{}", state.turns), &state.reply)]
		}
		Output::Done { reason } => {
			state.turns += 1;
			state.reply.clear();
			state.running = false;

			vec![Action::EndTurn(reason.as_ref().map(to_json))]
		}
		Output::Plan { entries } => vec![emit(&Update::SessionPlan(PlanUpdate { session: identifier(), entries }))],
		Output::Options { model, images } => {
			vec![emit(&Update::SessionConfigurationOptions(ConfigurationOptionsUpdate {
				session: identifier(),
				configuration_options: vec![model_option(model, images)],
			}))]
		}
		Output::Update { mut update } => {
			update["session"] = json!(session);

			vec![Action::Emit(update.to_string())]
		}
		Output::Image => vec![emit(&Update::SessionMessage(MessageUpdate {
			session: identifier(),
			message: MessageIdentifier::new("image"),
			role: MessageRole::Assistant,
			content: Some(vec![ContentBlock::Image(ImageContent {
				image: ImageIdentifier::new("image"),
				media_type: ImageMediaType::Png,
				length: 1,
				width: 1,
				height: 1,
			})]),
			senders: Vec::new(),
		}))],
		Output::Ask(asked) => vec![Action::AskPermission(to_json(&permission_request(asked)))],
		Output::Question(asked) => vec![Action::AskQuestion(to_json(&question(&asked)))],
		Output::SignIn { hint } => vec![Action::SignInRequired(hint)],
		Output::Stop => vec![Action::Stop],
		Output::Trap => panic!("the agent asked for a trap"),
		// A session ignores what only a listing reads.
		Output::Models(_) | Output::More { .. } => Vec::new(),
	};
}

fn details(session: &str, agent_session: Option<AgentSessionIdentifier>, title: Option<String>) -> Action {
	return emit(&Update::SessionDetails(SessionDetailsUpdate {
		session: SessionIdentifier::new(session),
		agent_session,
		title,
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
	}));
}

fn message(session: &str, message: &str, text: &str) -> Action {
	return emit(&Update::SessionMessage(MessageUpdate {
		session: SessionIdentifier::new(session),
		message: MessageIdentifier::new(message),
		role: MessageRole::Assistant,
		content: Some(vec![ContentBlock::Text(TextContent::new(text))]),
		senders: Vec::new(),
	}));
}

fn model_option(current: String, images: Option<ImageSupport>) -> ConfigurationOption {
	let choice = |value: &str, images: Option<ImageSupport>| {
		return ConfigurationOptionChoice {
			value: value.to_owned(),
			name: value.to_owned(),
			description: None,
			unrestricted: false,
			images,
		};
	};

	return ConfigurationOption {
		identifier: ConfigurationOptionIdentifier::new("model"),
		name: "Model".to_owned(),
		description: None,
		category: ConfigurationOptionCategory::Model,
		control: ConfigurationOptionControl::Select(SelectControl {
			current_value: current,
			choices: vec![choice("small", None), choice("large", images)],
		}),
	};
}

fn permission_request(asked: AskedPermission) -> PermissionRequest {
	return PermissionRequest {
		identifier: PermissionRequestIdentifier::new("request"),
		tool_call: None,
		title: "Run a command".to_owned(),
		detail: asked.detail,
		characters_left_out: None,
		content: asked.content,
		options: asked.options.unwrap_or_else(|| {
			return vec![PermissionOption {
				identifier: PermissionOptionIdentifier::new("allow"),
				name: "Allow".to_owned(),
				kind: PermissionOptionKind::AllowOnce,
				characters_left_out: None,
			}];
		}),
		status: PermissionRequestStatus::Pending,
		selected_option: None,
		answered_by: None,
	};
}

fn question(asked: &AskedChoice) -> Question {
	let option = |identifier: &str| {
		return QuestionOption {
			identifier: QuestionOptionIdentifier::new(identifier),
			label: identifier.to_owned(),
			description: None,
			characters_left_out: None,
		};
	};

	return Question {
		identifier: QuestionIdentifier::new("question"),
		title: "Go on?".to_owned(),
		detail: None,
		characters_left_out: None,
		input: QuestionInput::Choice(ChoiceInput {
			options: vec![option("yes"), option("no")],
			multiple: asked.multiple,
			takes_text: asked.takes_text,
		}),
		status: QuestionStatus::Pending,
		answer: None,
		answered_by: None,
	};
}

fn emit(update: &Update) -> Action {
	return Action::Emit(to_json(update));
}

fn write(value: &serde_json::Value) -> Action {
	return Action::Write(format!("{value}\n").into_bytes());
}

fn to_json(value: &impl serde::Serialize) -> String {
	return serde_json::to_string(value).expect("a value of the session model encodes as JSON");
}

// The export macro expands to `unsafe` exported functions.
#[allow(unsafe_code)]
mod export {
	use super::Plugin;

	super::bindings::export!(Plugin with_types_in super::bindings);
}
