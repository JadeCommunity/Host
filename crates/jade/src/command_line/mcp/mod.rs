//! `jade mcp`: the tools by which an agent starts other sessions and works with
//! them, as an MCP server over standard input and output (D-0160).
//!
//! The host gives the process of each agent where to find it and a secret, and the
//! agent starts this command with them. The host does the work. This server
//! translates, and holds nothing.
//!
//! It speaks the small part of the protocol that tools need, by itself: the start,
//! `ping`, `tools/list` and `tools/call`. The crate `rmcp` with its smallest server
//! would bring 30 crates that the host does not have yet.

use super::error::McpError;
use jade_host::agent::SECRET_VARIABLE;
use jade_host::agent::SOCKET_VARIABLE;
use jade_protocol::SessionSecret;
use std::env;
use std::path::PathBuf;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::io::stdin;
use tokio::io::stdout;

mod server;
mod tools;

#[cfg(test)]
mod tests;

/// Serves the tools to the agent that started this process, until it closes the
/// standard input.
pub(super) async fn mcp() -> Result<(), McpError> {
	let socket = env::var_os(SOCKET_VARIABLE).map(PathBuf::from);
	let secret = env::var(SECRET_VARIABLE).ok().map(SessionSecret::new);

	let (Some(socket), Some(secret)) = (socket, secret) else {
		return Err(McpError::NoAgent);
	};

	let mut server = server::Server::new(tools::Tools::connect(&socket, secret).await?);
	let mut lines = BufReader::new(stdin()).lines();
	let mut output = stdout();

	while let Some(line) = lines.next_line().await.map_err(McpError::Agent)? {
		if line.trim().is_empty() {
			continue;
		}

		let Some(answer) = server.answer(&line).await else {
			continue;
		};

		output
			.write_all(format!("{answer}\n").as_bytes())
			.await
			.map_err(McpError::Agent)?;
		output.flush().await.map_err(McpError::Agent)?;
	}

	return Ok(());
}
