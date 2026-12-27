//! What the changes of a session need to hear of it (T-0242): that its agent edited a
//! file, that it rests, and that it settled or is gone. Never what it says.

use jade_protocol::SessionIdentifier;
use jade_protocol::SessionState;
use jade_protocol::TurnState;
use jade_protocol::Update;
use std::sync::OnceLock;
use tokio::sync::mpsc;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::UnboundedSender;

/// Something that happened to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSign {
	/// Its agent said that it edited a file.
	Edited,

	/// A turn ended, or the person brought the session back.
	Rests,

	Settled,

	/// The person deleted the session. One that works settles only when its turn ends.
	Deleted,

	/// The session left the index.
	Removed,
}

impl SessionSign {
	fn of(update: &Update) -> Option<Self> {
		return match update {
			Update::SessionDiff(_) => Some(Self::Edited),
			Update::SessionTurn(turn) if turn.state == TurnState::Idle => Some(Self::Rests),
			Update::SessionDetails(details) => match details.state {
				Some(SessionState::Active) => Some(Self::Rests),
				Some(SessionState::Settled) => Some(Self::Settled),
				_ => None,
			},
			_ => None,
		};
	}
}

/// Passes the signs of all sessions on to whoever follows them. The records send them
/// with their locks held, so it only puts them into a queue.
#[derive(Default)]
pub(super) struct SessionSigns {
	follower: OnceLock<UnboundedSender<(SessionIdentifier, SessionSign)>>,
}

impl SessionSigns {
	/// The signs from now on. The last call gets none when another one came before.
	pub(super) fn follow(&self) -> UnboundedReceiver<(SessionIdentifier, SessionSign)> {
		let (sender, receiver) = mpsc::unbounded_channel();
		let _ = self.follower.set(sender);

		return receiver;
	}

	pub(super) fn tell(&self, session: &SessionIdentifier, sign: SessionSign) {
		if let Some(follower) = self.follower.get() {
			let _ = follower.send((session.clone(), sign));
		}
	}

	/// Tells what `update` of `session` means, when it means something.
	pub(super) fn tell_update(&self, session: &SessionIdentifier, update: &Update) {
		if let Some(sign) = SessionSign::of(update) {
			self.tell(session, sign);
		}
	}
}
