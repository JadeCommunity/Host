//! Tests of the connection against a real host socket, as the socket tests
//! of `jade-host` do, with short paths (macOS limits a socket path to about
//! 104 bytes).

mod closing;
mod long;
mod name;
mod reconnect;
mod request;
mod restart;
pub mod support;
mod version;
