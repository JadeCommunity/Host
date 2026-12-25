//! The local socket (D-0029) and the protocol that runs on it (D-0035,
//! D-0041, D-0053).
//!
//! The host listens on a Unix socket in the state directory. Every client
//! gets a connection, and a connection speaks the protocol of
//! [`jade_protocol`]: it starts with `initialize`, then calls methods and
//! subscribes to topics.
//!
//! The transport sits behind the traits in [`transport`] (D-0049). The
//! connection code only reads and writes frames, so a named pipe or a
//! WebSocket needs a new [`Listener`] and nothing else.
//!
//! This module has the mechanism: a [`Router`] with the methods and topics, which
//! the other modules add, and a [`Server`] that runs it.

pub use self::caller::Caller;
pub use self::error::SocketError;
pub use self::payload::Payload;
pub use self::register::MethodFailure;
pub use self::register::add_method;
pub use self::register::add_method_with_caller;
pub(crate) use self::register::encode;
pub use self::router::LaterRouter;
pub use self::router::MethodFuture;
pub use self::router::Router;
pub use self::server::Server;
pub use self::topic::DEFAULT_RETENTION;
pub use self::topic::Snapshot;
pub use self::topic::Topic;
pub use self::transport::FrameReader;
pub use self::transport::FrameWriter;
pub use self::transport::Listener;
pub use self::transport::StreamReader;
pub use self::transport::StreamWriter;
pub use self::unix::UnixSocketListener;

mod caller;
mod connection;
mod error;
mod idempotency;
mod outgoing;
mod payload;
mod register;
mod router;
mod server;
mod topic;
pub mod transport;
mod unix;

#[cfg(test)]
mod tests;
