//! `host/stop`: a client asks the host to end, which it does only when that
//! ends no work (T-0158).
//!
//! A signal ends the host too, and with it the turns that run (D-0042).

use crate::agent::Sessions;
use crate::socket::Router;
use crate::socket::add_method;
use jade_protocol::HostStopError;
use jade_protocol::method::Empty;
use jade_protocol::method::HostStop;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::sleep;

/// How long the host still serves after it agreed to stop, so that the answer
/// reaches the client that asked.
const ANSWER_TIME: Duration = Duration::from_millis(100);

/// Tells the program that runs the host that a client asked it to stop, and
/// that the sessions are closed for it. Clones share the request.
#[derive(Debug, Clone, Default)]
pub struct StopRequest {
	notify: Arc<Notify>,
}

impl StopRequest {
	/// Waits until the host agreed to stop and had the time to answer.
	pub async fn accepted(&self) {
		self.notify.notified().await;
		sleep(ANSWER_TIME).await;
	}
}

/// Adds `host/stop` to `router`. It closes `sessions` when they have no work,
/// and tells `request` then.
#[must_use]
pub fn add_host_stop(router: Router, sessions: &Sessions, request: &StopRequest) -> Router {
	let state = (sessions.clone(), request.clone());

	return add_method::<HostStop, _, _, _, _>(router, &state, |(sessions, request), _: Empty| {
		return async move {
			sessions.close_when_idle()?;
			request.notify.notify_one();

			return Ok::<_, HostStopError>(());
		};
	});
}
