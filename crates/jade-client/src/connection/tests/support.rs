use crate::Backoff;
use crate::Client;
use crate::ClientConfiguration;
use crate::ConnectionState;
use crate::Subscription;
use crate::TopicUpdate;
use jade_host::socket::Router;
use jade_host::socket::Server;
use jade_host::socket::Topic as HostTopic;
use jade_host::socket::UnixSocketListener;
use jade_host::state::StateDirectory;
use jade_protocol::MAXIMUM_PAYLOAD_LENGTH;
use jade_protocol::RunIdentifier;
use jade_protocol::SessionIdentifier;
use jade_protocol::SessionRemoved;
use jade_protocol::Update;
use jade_protocol::location::socket_path_in;
use jade_protocol::method::Method;
use jade_protocol::method::NoError;
use serde_json::Value;
use serde_json::json;
use std::error::Error;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::copy_bidirectional;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tokio::time::timeout;

/// How many updates a topic of the host keeps unless a test says otherwise.
const DEFAULT_RETENTION: usize = 1024;

pub type TestResult = Result<(), Box<dyn Error>>;

/// Nothing in these tests takes this long, and a test that waits on a socket
/// must not hang the whole run.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// The waits between attempts, short so that the tests are quick.
pub const BACKOFF: Backoff = Backoff { initial: Duration::from_millis(10), maximum: Duration::from_millis(80) };

macro_rules! test_method {
	($name:ident, $wire:literal, $changes_state:literal) => {
		pub struct $name;

		impl Method for $name {
			const NAME: &'static str = $wire;
			const CHANGES_STATE: bool = $changes_state;

			type Parameters = Value;
			type Result = Value;
			type Error = NoError;
		}
	};
}

test_method!(Echo, "echo", false);
test_method!(Long, "long", false);
test_method!(Wait, "wait", false);
test_method!(Count, "count", true);
test_method!(Slow, "slow", true);
test_method!(Hang, "hang", true);

/// Runs `future`, and fails the test when it takes longer than [`PATIENCE`].
pub async fn within<T>(future: impl Future<Output = T>) -> Result<T, Box<dyn Error>> {
	return Ok(timeout(PATIENCE, future).await?);
}

/// What the handlers of the host did.
#[derive(Debug, Default)]
pub struct Counters {
	/// How many times a handler began.
	pub started: AtomicUsize,

	/// How many times a handler of a command finished.
	pub runs: AtomicUsize,
}

/// A host with the topics `index` and `agents` that the tests publish to,
/// and a few methods. It serves on the socket of a state directory.
pub struct TestHost {
	pub index: HostTopic,
	pub agents: HostTopic,
	pub counters: Arc<Counters>,
	pub run: RunIdentifier,
	server: Option<Server>,
	task: Option<JoinHandle<()>>,
}

impl TestHost {
	/// A host that is not serving yet. Its topics keep the last `retention`
	/// updates.
	pub fn new(retention: usize) -> Self {
		return Self::build(retention, false);
	}

	/// Like [`TestHost::new`], but the method `wait` never answers.
	pub fn hanging() -> Self {
		return Self::build(DEFAULT_RETENTION, true);
	}

	/// Starts listening on the socket of the state directory.
	pub fn serve(&mut self, state_directory: &Path) -> TestResult {
		let server = self.server.take().ok_or("the host already serves")?;

		let state = StateDirectory::open(state_directory)?;
		let listener = UnixSocketListener::bind_in(&state)?;

		self.task = Some(tokio::spawn(async move {
			let _ = server.serve(listener).await;
		}));

		return Ok(());
	}

	/// Stops the host as a crash does: the connections close and the host
	/// forgets its keys. The socket file goes away with the listener.
	pub async fn stop(&mut self) {
		let Some(task) = self.task.take() else {
			return;
		};

		task.abort();

		// Waits until the listener is dropped.
		let _ = task.await;
	}

	fn build(retention: usize, hang: bool) -> Self {
		let index = HostTopic::with_retention(retention);
		let agents = HostTopic::with_retention(retention);
		let counters = Arc::new(Counters::default());

		let waiting = Arc::clone(&counters);
		let counting = Arc::clone(&counters);
		let slow = Arc::clone(&counters);
		let hanging = Arc::clone(&counters);

		let router = Router::new()
			.topic("index", index.clone())
			.topic("agents", agents.clone())
			.query("echo", |parameters| async move { Ok(parameters.unwrap_or(Value::Null)) })
			.query("long", |_| async move { Ok(Value::String("a".repeat(MAXIMUM_PAYLOAD_LENGTH))) })
			.query("wait", move |_| {
				waiting.started.fetch_add(1, Ordering::SeqCst);

				return async move {
					if hang {
						sleep(Duration::from_secs(60)).await;
					}

					Ok(json!("answered"))
				};
			})
			.command("count", move |_| {
				let counters = Arc::clone(&counting);

				return async move {
					counters.started.fetch_add(1, Ordering::SeqCst);

					Ok(json!({ "run": counters.runs.fetch_add(1, Ordering::SeqCst) + 1 }))
				};
			})
			.command("slow", move |_| {
				let counters = Arc::clone(&slow);

				return async move {
					counters.started.fetch_add(1, Ordering::SeqCst);
					sleep(Duration::from_millis(300)).await;

					Ok(json!({ "run": counters.runs.fetch_add(1, Ordering::SeqCst) + 1 }))
				};
			})
			.command("hang", move |_| {
				hanging.started.fetch_add(1, Ordering::SeqCst);

				return async move {
					sleep(Duration::from_secs(60)).await;

					Ok(Value::Null)
				};
			});

		let server = Server::new(router);

		return Self { index, agents, counters, run: server.run().clone(), server: Some(server), task: None };
	}
}

impl Drop for TestHost {
	fn drop(&mut self) {
		let Some(task) = &self.task else {
			return;
		};

		task.abort();
	}
}

/// A socket that forwards every connection to the host, and that a test can
/// cut. A real host keeps running when it does, as when a connection drops.
pub struct Proxy {
	shared: Arc<ProxyShared>,
	task: JoinHandle<()>,
}

struct ProxyShared {
	refusing: AtomicBool,
	accepted: AtomicUsize,
	connections: Mutex<JoinSet<()>>,
}

impl Proxy {
	/// Listens on `socket` and forwards to the host at `upstream`. Must run
	/// inside a Tokio runtime.
	pub fn start(socket: &Path, upstream: PathBuf) -> Result<Self, Box<dyn Error>> {
		let listener = UnixListener::bind(socket)?;

		let shared = Arc::new(ProxyShared {
			refusing: AtomicBool::new(false),
			accepted: AtomicUsize::new(0),
			connections: Mutex::new(JoinSet::new()),
		});

		let task = tokio::spawn(accept(listener, upstream, Arc::clone(&shared)));

		return Ok(Self { shared, task });
	}

	/// While `refuse` is set, the proxy closes every new connection at once.
	pub fn refuse_new_connections(&self, refuse: bool) {
		self.shared.refusing.store(refuse, Ordering::SeqCst);
	}

	/// Closes every connection that goes through the proxy.
	pub fn sever(&self) {
		self.shared
			.connections
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.abort_all();
	}

	/// How many connections reached the proxy, refused ones included.
	pub fn accepted(&self) -> usize {
		return self.shared.accepted.load(Ordering::SeqCst);
	}
}

impl Drop for Proxy {
	fn drop(&mut self) {
		self.task.abort();
		self.shared
			.connections
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.abort_all();
	}
}

async fn accept(listener: UnixListener, upstream: PathBuf, shared: Arc<ProxyShared>) {
	while let Ok((mut downstream, _)) = listener.accept().await {
		shared.accepted.fetch_add(1, Ordering::SeqCst);

		if shared.refusing.load(Ordering::SeqCst) {
			continue;
		}

		let upstream = upstream.clone();

		shared
			.connections
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.spawn(async move {
				if let Ok(mut host) = UnixStream::connect(&upstream).await {
					let _ = copy_bidirectional(&mut downstream, &mut host).await;
				}
			});
	}
}

/// A temporary state directory with a short path.
pub struct Harness {
	_directory: TempDir,
	pub state_directory: PathBuf,
	pub proxy_socket: PathBuf,
}

impl Harness {
	pub fn new() -> Result<Self, Box<dyn Error>> {
		let directory = tempfile::Builder::new().prefix("jc").tempdir_in("/tmp")?;
		let state_directory = directory.path().join("s");
		let proxy_socket = directory.path().join("p.sock");

		return Ok(Self { _directory: directory, state_directory, proxy_socket });
	}

	/// The configuration of a client that connects straight to the host, at the
	/// socket that the host's state directory names.
	pub fn direct(&self) -> ClientConfiguration {
		return ClientConfiguration {
			backoff: BACKOFF,
			..ClientConfiguration::in_state_directory(&self.state_directory)
		};
	}

	/// The configuration of a client that connects through a [`Proxy`].
	pub fn through_proxy(&self) -> ClientConfiguration {
		return ClientConfiguration { backoff: BACKOFF, ..ClientConfiguration::new(&self.proxy_socket) };
	}

	pub fn proxy(&self) -> Result<Proxy, Box<dyn Error>> {
		return Proxy::start(&self.proxy_socket, socket_path_in(&self.state_directory));
	}
}

/// The payload of an update that tells that a session left the index. The
/// name tells the updates apart.
pub fn removed(name: &str) -> Value {
	return json!({ "kind": "index/sessionRemoved", "session": name });
}

/// The update that [`removed`] makes, as the client hands it over.
pub fn removed_update(name: &str) -> Update {
	return Update::IndexSessionRemoved(SessionRemoved { session: SessionIdentifier::new(name) });
}

/// Waits until the connection is in a state that `predicate` accepts.
pub async fn wait_for_state(
	client: &Client,
	predicate: impl FnMut(&ConnectionState) -> bool,
) -> Result<ConnectionState, Box<dyn Error>> {
	let mut receiver = client.watch_state();
	let state = within(receiver.wait_for(predicate)).await??;

	return Ok(*state);
}

pub async fn wait_until_connected(client: &Client) -> TestResult {
	wait_for_state(client, |state| return matches!(state, ConnectionState::Connected)).await?;

	return Ok(());
}

pub async fn wait_until_reconnecting(client: &Client) -> TestResult {
	wait_for_state(client, |state| return matches!(state, ConnectionState::Reconnecting { .. })).await?;

	return Ok(());
}

/// Returns after the host handled every subscription that the client sent
/// before. The host reads a connection's frames in order and handles a
/// subscription before it reads the next frame.
pub async fn barrier(client: &Client) -> TestResult {
	within(client.request::<Echo>(&json!("barrier"))).await??;

	return Ok(());
}

pub async fn next_update(subscription: &mut Subscription) -> Result<TopicUpdate, Box<dyn Error>> {
	return Ok(within(subscription.next()).await??);
}

/// Waits for the next update of a subscription while it publishes to `topic`,
/// so that the update comes as soon as the client subscribes on the host. A
/// subscription that starts without a sequence number gets only the updates
/// published after it.
pub async fn next_update_while_publishing(
	subscription: &mut Subscription,
	topic: &HostTopic,
) -> Result<TopicUpdate, Box<dyn Error>> {
	let waiting = async {
		loop {
			tokio::select! {
				update = subscription.next() => return update,
				() = sleep(Duration::from_millis(10)) => {
					topic.publish(removed("probe"));
				}
			}
		}
	};

	return Ok(within(waiting).await??);
}

/// Waits until `condition` holds.
pub async fn wait_until(condition: impl Fn() -> bool + Send + Sync) -> TestResult {
	within(async {
		while !condition() {
			sleep(Duration::from_millis(5)).await;
		}
	})
	.await?;

	return Ok(());
}
