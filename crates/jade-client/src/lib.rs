//! The client library that talks to a running host (D-0031).
//!
//! A [`Client`] keeps one connection to a host alive. It connects to the
//! local socket and agrees on a protocol version with `initialize`. When the
//! connection drops, it connects again by itself, waiting longer after each
//! failed attempt up to a limit ([`Backoff`]), and then picks up where it
//! stopped (D-0029, D-0041, D-0081):
//!
//! - After a reconnect to the same run of the host, each subscription starts
//!   again from the last sequence number it saw, and each request that the
//!   host did not answer is sent again with the same idempotency key.
//! - After a reconnect to a host that restarted, each subscription starts
//!   again without a sequence number, so that the topic begins with a
//!   snapshot. A request that carries a key and went unanswered fails with
//!   [`RequestError::HostRestarted`], because the host forgot its keys and
//!   could run the request twice. A request without a key changes nothing
//!   on the host, so the client sends it again.
//! - When the host closes a subscription because the client fell behind, or
//!   no longer keeps the updates the client needs, the client subscribes
//!   again without a sequence number.
//! - An update that does not fit in a frame arrives in parts, and the
//!   subscription gives it whole (T-0151).
//!
//! [`Client::state`] and [`Client::watch_state`] report the state of the
//! connection, for a UI to show. [`Client::watch_run`] reports the run of the
//! host, so that a reader knows when the host restarted.
//!
//! [`ProfileLists`] keeps the lists of sessions, agents and projects current
//! on top of the connection (D-0082). A client has no UI code.
//!
//! [`LiveSession`] keeps the state of one session current: its transcript, plan,
//! configuration options, slash commands, usage, turn, and the permission
//! requests and questions that wait for an answer (D-0040, D-0041), and
//! keeps who answered the ones that closed while it followed the session.
//!
//! The client depends on `jade-protocol` and not on `jade-host`, so that the
//! mobile applications do not carry the plugin runtime (D-0031). The path of
//! the socket comes from [`jade_protocol::location`], which the host uses
//! too.

pub use self::backoff::Backoff;
pub use self::client::Client;
pub use self::configuration::ClientConfiguration;
pub use self::configuration::DEFAULT_HANDSHAKE_TIMEOUT;
pub use self::error::RequestError;
pub use self::error::SubscriptionError;
pub use self::lists::Change;
pub use self::lists::Entry;
pub use self::lists::List;
pub use self::lists::ListError;
pub use self::lists::ListStatus;
pub use self::lists::Listing;
pub use self::lists::Loaded;
pub use self::lists::ProfileLists;
pub use self::session::Ask;
pub use self::session::AskKey;
pub use self::session::LiveSession;
pub use self::session::SessionReading;
pub use self::session::SessionStatus;
pub use self::state::ConnectionState;
pub use self::subscription::Subscription;
pub use self::subscription::TopicUpdate;

mod backoff;
mod client;
mod command;
mod configuration;
mod connection;
mod error;
mod lists;
mod session;
mod state;
mod subscription;
