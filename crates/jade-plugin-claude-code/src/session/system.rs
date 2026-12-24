//! The frames about the session itself.

use super::Session;
use crate::action::Action;
use crate::detection::SIGN_IN_HINT;
use crate::frame::SystemFrame;
use jade_protocol::AgentSessionIdentifier;
use jade_protocol::SessionDetailsUpdate;
use jade_protocol::Update;

impl Session {
	pub(super) fn on_system(&mut self, frame: &SystemFrame) -> Vec<Action> {
		return match frame.subtype.as_str() {
			"init" => self.on_init(frame),
			"status" => self.on_status(frame),
			"session_title_changed" => self.on_title(frame),
			_ => Vec::new(),
		};
	}

	/// Claude Code is not signed in. The host ends the turn and the process
	/// for this action, because Claude Code can do nothing before the person
	/// signs in.
	pub(super) fn sign_in_required(&mut self) -> Vec<Action> {
		let mut actions = self.close_turn();
		actions.push(Action::SignInRequired(SIGN_IN_HINT.to_owned()));

		return actions;
	}

	/// The first frame of a session, and of each turn that follows. It names
	/// the session and the model.
	fn on_init(&mut self, frame: &SystemFrame) -> Vec<Action> {
		let mut actions = Vec::new();

		if let Some(identifier) = &frame.session_id
			&& self.agent_identifier.as_ref() != Some(identifier)
		{
			self.agent_identifier = Some(identifier.clone());
			actions.push(self.details(Some(identifier), None));
		}

		let followed_model = frame
			.model
			.as_deref()
			.is_some_and(|model| return self.configuration.follow_model(model));

		let followed_mode = self.follow_permission_mode(frame);

		if followed_model || followed_mode {
			actions.extend(self.configuration_options());
		}

		return actions;
	}

	/// A change of the permission mode that the person did not ask for, as when
	/// Claude Code leaves plan mode.
	fn on_status(&mut self, frame: &SystemFrame) -> Vec<Action> {
		if !self.follow_permission_mode(frame) {
			return Vec::new();
		}

		return self.configuration_options();
	}

	fn follow_permission_mode(&mut self, frame: &SystemFrame) -> bool {
		return frame
			.permission_mode
			.as_deref()
			.is_some_and(|mode| return self.configuration.follow_permission_mode(mode));
	}

	fn on_title(&self, frame: &SystemFrame) -> Vec<Action> {
		let Some(title) = frame.title.as_deref().filter(|title| return !title.is_empty()) else {
			return Vec::new();
		};

		return vec![self.details(None, Some(title))];
	}

	fn details(&self, agent_session: Option<&str>, title: Option<&str>) -> Action {
		return Action::Emit(Update::SessionDetails(SessionDetailsUpdate {
			session: self.identifier.clone(),
			agent_session: agent_session.map(AgentSessionIdentifier::new),
			title: title.map(str::to_owned),
			state: None,
			waiting_for_person: None,
			settles_after_turn: None,
			error: None,
			updated_at: None,
			lines_added: None,
			lines_removed: None,
		}));
	}
}
