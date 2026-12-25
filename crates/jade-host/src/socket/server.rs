use super::connection;
use super::idempotency::DEFAULT_CAPACITY;
use super::idempotency::IdempotencyStore;
use super::router::Router;
use super::transport::Listener;
use crate::agent::identifier::random_identifier;
use jade_protocol::Capabilities;
use jade_protocol::RunIdentifier;
use jade_protocol::SUPPORTED_VERSIONS;
use jade_protocol::VersionRange;
use std::io;
use std::sync::Arc;
use tokio::task::JoinSet;

/// What every connection of a host shares.
pub(super) struct Shared {
	pub router: Router,
	pub idempotency: IdempotencyStore,
	pub versions: VersionRange,
	pub capabilities: Capabilities,

	/// Made when the server is created, which is when the host starts.
	pub run: RunIdentifier,
}

/// The host's side of the protocol: it accepts connections and serves the
/// methods and topics of a [`Router`].
pub struct Server {
	shared: Arc<Shared>,
}

impl Server {
	#[must_use]
	pub fn new(router: Router) -> Self {
		let shared = Shared {
			router,
			idempotency: IdempotencyStore::new(DEFAULT_CAPACITY),
			versions: SUPPORTED_VERSIONS,
			// Streams come with M-0002 (D-0053).
			capabilities: Capabilities { streams: false, update_parts: true },
			run: RunIdentifier::new(random_identifier()),
		};

		return Self { shared: Arc::new(shared) };
	}

	/// The identifier of this run of the host, which `initialize` returns
	/// (D-0081).
	#[must_use]
	pub fn run(&self) -> &RunIdentifier {
		return &self.shared.run;
	}

	/// Accepts connections from `listener` and serves each one in a task.
	///
	/// This returns only when accepting fails. Dropping the future, or
	/// aborting the task that runs it, closes every connection.
	///
	/// # Errors
	///
	/// Returns the error of the listener.
	pub async fn serve<L>(&self, mut listener: L) -> io::Result<()>
	where
		L: Listener,
	{
		let mut connections = JoinSet::new();

		loop {
			let (reader, writer) = listener.accept().await?;
			connections.spawn(connection::run(reader, writer, Arc::clone(&self.shared)));

			while connections.try_join_next().is_some() {}
		}
	}
}
