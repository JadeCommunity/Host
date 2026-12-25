//! The `jade` command (D-0065): `jade serve` runs the host, and the other
//! subcommands talk to the running host over its socket.

use clap::Args;
use clap::Parser;
use clap::Subcommand;
use std::io;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

pub use self::error::CommandLineError;
pub use self::error::HostError;
pub use self::error::McpError;
pub use self::error::NoStateDirectory;
pub use self::error::RequestError;
pub use self::error::RestartError;
pub use self::error::ServeError;
pub use self::report::StatusReport;
pub use self::state_directory::ChosenStateDirectory;
pub use self::state_directory::STATE_DIRECTORY_VARIABLE;
pub use self::state_directory::StateDirectoryArguments;
pub use self::state_directory::StateDirectorySource;

mod error;
mod host;
mod host_client;
mod mcp;
mod report;
mod restart;
mod serve;
mod state_directory;
mod status;
mod stop;

#[cfg(test)]
mod tests;

/// The Jade host and its command line.
#[derive(Debug, Parser)]
#[command(name = "jade", version, about, arg_required_else_help = true)]
pub struct CommandLine {
	#[command(subcommand)]
	pub command: Command,
}

/// The subcommands of `jade`.
#[derive(Debug, Subcommand)]
pub enum Command {
	/// Run the host: listen on the socket of the state directory until a signal ends it.
	Serve(ServeArguments),

	/// Print what the running host is doing, and whether a session works.
	#[command(after_help = "Ends with 3 when no host runs.")]
	Status(StatusArguments),

	/// Stop the running host, unless a session works or waits for you.
	#[command(after_help = "Ends with 3 when no host runs, and with 4 when the host goes on.")]
	Stop(StopArguments),

	/// Stop the running host if one runs, unless a session works or waits for you, and start another in the background.
	#[command(after_help = "Ends with 4 when the host goes on, and no other starts.")]
	Restart(RestartArguments),

	/// Serve the tools by which an agent starts other sessions, over standard input and output.
	#[command(after_help = "The agents of a host run it. It does nothing outside of one.")]
	Mcp,
}

/// The arguments of `jade serve`.
#[derive(Debug, Args, Clone, Default, PartialEq, Eq)]
pub struct ServeArguments {
	/// Which state directory to run on.
	#[command(flatten)]
	pub state: StateDirectoryArguments,

	/// The configuration file.
	#[arg(
		long = "config",
		value_name = "FILE",
		help = "The configuration file, which must exist [default: $XDG_CONFIG_HOME/jade/config.toml, or 		        ~/.config/jade/config.toml, when there is one]"
	)]
	pub configuration: Option<PathBuf>,
}

/// The arguments of `jade status`.
#[derive(Debug, Args, Clone, Default, PartialEq, Eq)]
pub struct StatusArguments {
	/// Which state directory to ask.
	#[command(flatten)]
	pub state: StateDirectoryArguments,

	/// Print the answer of the host as JSON, on one line.
	#[arg(long)]
	pub json: bool,
}

/// The arguments of `jade stop`.
#[derive(Debug, Args, Clone, Default, PartialEq, Eq)]
pub struct StopArguments {
	/// Which state directory the host to stop runs on.
	#[command(flatten)]
	pub state: StateDirectoryArguments,

	#[command(flatten)]
	pub ending: EndingArguments,
}

/// The arguments of `jade restart`.
#[derive(Debug, Args, Clone, Default, PartialEq, Eq)]
pub struct RestartArguments {
	/// What the new host gets.
	#[command(flatten)]
	pub serve: ServeArguments,

	#[command(flatten)]
	pub ending: EndingArguments,
}

/// Whether a command that ends the host can end work with it.
///
/// It does not unless it is asked to. A refusal costs another command, and
/// often an agent types the first one, while work that ended is lost.
#[derive(Debug, Args, Clone, Copy, Default, PartialEq, Eq)]
pub struct EndingArguments {
	/// End the work of the sessions too: their turns end as interrupted.
	#[arg(long)]
	pub force: bool,
}

impl CommandLine {
	/// Runs the command and says on the standard error what went wrong. The
	/// exit code is 0 when the command did what it was asked, and the one of the
	/// error when not.
	pub fn run(self) -> ExitCode {
		let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
			Ok(runtime) => runtime,
			Err(error) => {
				report(&format!("cannot start the runtime: {error}"));

				return ExitCode::FAILURE;
			}
		};

		return match runtime.block_on(self.execute()) {
			Ok(()) => ExitCode::SUCCESS,
			Err(error) => {
				report(&error.to_string());

				error.exit_code()
			}
		};
	}

	/// Runs the command inside a Tokio runtime.
	///
	/// # Errors
	///
	/// Returns the error of the command that ran.
	pub async fn execute(self) -> Result<(), CommandLineError> {
		return match self.command {
			Command::Serve(arguments) => Ok(serve::serve(&arguments).await?),
			Command::Status(arguments) => Ok(status::status(&arguments).await?),
			Command::Stop(arguments) => Ok(stop::stop(&arguments).await?),
			Command::Restart(arguments) => Ok(restart::restart(&arguments).await?),
			Command::Mcp => Ok(mcp::mcp().await?),
		};
	}
}

fn report(message: &str) {
	// Nothing is left to report a failed write of the report to.
	let _ = writeln!(io::stderr().lock(), "jade: {message}");
}
