use super::caller::Caller;
use super::topic::Topic;
use jade_protocol::ErrorObject;
use jade_protocol::error_code;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::SetOnce;

/// The future that a method returns.
pub type MethodFuture = Pin<Box<dyn Future<Output = Result<Value, ErrorObject>> + Send>>;

pub(super) type Handler = Arc<dyn Fn(Caller, Option<Value>) -> MethodFuture + Send + Sync>;

/// Finds the topic that a name names, from the part of the name after the
/// prefix of its family.
type TopicFinder = Arc<dyn Fn(&str) -> Option<Topic> + Send + Sync>;

/// Whether a method changes state. A command needs an idempotency key, and
/// the host runs it once per key (D-0041).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MethodKind {
	Query,
	Command,
}

#[derive(Clone)]
pub(super) struct Method {
	pub kind: MethodKind,
	pub handler: Handler,
}

/// The methods and the topics that a host serves.
///
/// `initialize`, `subscribe` and `unsubscribe` belong to the connection, and
/// a method with one of those names is never called.
#[derive(Default)]
pub struct Router {
	methods: HashMap<String, Method>,
	topics: HashMap<String, Topic>,
	families: Vec<(String, TopicFinder)>,

	/// The rest of what the host serves, once it is there.
	later: Option<LaterRouter>,
}

/// The methods and the topics that a host serves once it has loaded what they
/// need. Clones share them.
///
/// A request for one of them waits until they are there, and holds no other
/// request back.
#[derive(Clone, Default)]
pub struct LaterRouter(Arc<SetOnce<Router>>);

impl LaterRouter {
	#[must_use]
	pub fn new() -> Self {
		return Self::default();
	}

	/// Starts to serve `router`, whose methods and topics are none of those
	/// that the host serves already. Only the first call does it.
	pub fn serve(&self, router: Router) {
		let _ = self.0.set(router);
	}
}

impl Router {
	#[must_use]
	pub fn new() -> Self {
		return Self::default();
	}

	/// Adds a method that does not change state. A client can repeat it
	/// freely.
	#[must_use]
	pub fn query<F, Fut>(self, name: impl Into<String>, handler: F) -> Self
	where
		F: Fn(Option<Value>) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<Value, ErrorObject>> + Send + 'static,
	{
		return self.method(name.into(), MethodKind::Query, move |_, parameters| return handler(parameters));
	}

	/// Adds a method that changes state. Requests to it carry an idempotency
	/// key, and the host answers a repeated key with the first result without
	/// running the handler again.
	#[must_use]
	pub fn command<F, Fut>(self, name: impl Into<String>, handler: F) -> Self
	where
		F: Fn(Option<Value>) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<Value, ErrorObject>> + Send + 'static,
	{
		return self.method(name.into(), MethodKind::Command, move |_, parameters| return handler(parameters));
	}

	/// Adds a topic that clients subscribe to by name.
	#[must_use]
	pub fn topic(mut self, name: impl Into<String>, topic: Topic) -> Self {
		self.topics.insert(name.into(), topic);

		return self;
	}

	/// Adds the topics whose names start with `prefix`, such as the topic of
	/// each session, which come and go while the host runs. `find` gets the
	/// rest of the name and returns the topic, or nothing when there is none.
	/// A topic added with [`topic`](Self::topic) wins over a family.
	#[must_use]
	pub fn topic_family<F>(mut self, prefix: impl Into<String>, find: F) -> Self
	where
		F: Fn(&str) -> Option<Topic> + Send + Sync + 'static,
	{
		self.families.push((prefix.into(), Arc::new(find)));

		return self;
	}

	/// Adds the methods and the topics that come later.
	#[must_use]
	pub fn later(mut self, router: LaterRouter) -> Self {
		self.later = Some(router);

		return self;
	}

	pub(super) fn find_method(&self, name: &str) -> Option<&Method> {
		return self.methods.get(name).or_else(|| return self.arrived()?.find_method(name));
	}

	pub(super) fn find_topic(&self, name: &str) -> Option<Topic> {
		if let Some(topic) = self.topics.get(name) {
			return Some(topic.clone());
		}

		let found = self.families.iter().find_map(|(prefix, find)| {
			let rest = name.strip_prefix(prefix.as_str()).filter(|rest| return !rest.is_empty())?;

			return find(rest);
		});

		return found.or_else(|| return self.arrived()?.find_topic(name));
	}

	/// Whether everything that the host serves is there, so that what is not
	/// found does not exist.
	pub(super) fn is_whole(&self) -> bool {
		return self.later.is_none() || self.arrived().is_some();
	}

	/// Waits until everything that the host serves is there.
	pub(super) async fn whole(&self) {
		if let Some(LaterRouter(later)) = &self.later {
			later.wait().await;
		}
	}

	fn arrived(&self) -> Option<&Self> {
		return self.later.as_ref()?.0.get();
	}

	/// Adds a method whose handler also gets the client that calls it.
	pub(super) fn method<F, Fut>(mut self, name: String, kind: MethodKind, handler: F) -> Self
	where
		F: Fn(Caller, Option<Value>) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<Value, ErrorObject>> + Send + 'static,
	{
		let handler: Handler = Arc::new(move |caller, parameters| return Box::pin(handler(caller, parameters)));
		self.methods.insert(name, Method { kind, handler });

		return self;
	}
}

/// Runs a handler in its own task, so that a panic becomes an error response
/// and a client that disconnects does not stop it halfway.
pub(super) async fn run_handler(
	handler: &Handler,
	caller: Caller,
	parameters: Option<Value>,
) -> Result<Value, ErrorObject> {
	let future = handler(caller, parameters);

	return tokio::spawn(future)
		.await
		.unwrap_or_else(|_| Err(ErrorObject::new(error_code::INTERNAL_ERROR, "the method failed")));
}
