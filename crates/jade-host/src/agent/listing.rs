use super::process::AgentProcess;
use crate::environment::HostEnvironment;
use crate::plugin::CallError;
use crate::plugin::ListingAnswer;
use crate::plugin::Plugin;
use jade_protocol::AgentOffer;
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Mutex;
use tokio::sync::oneshot;
use tokio::sync::oneshot::error::TryRecvError;
use tokio::time::timeout;

/// How long a listing may run before the host stops the agent, when the host
/// sets no other value. Claude Code and Pi answered in 5 and 8 seconds when
/// nothing of them was in the disk cache (T-0078).
pub const DEFAULT_LISTING_LIMIT: Duration = Duration::from_secs(30);

/// How long an agent that listed its models has to end on its own before the
/// host kills it. Both agents end at the end of their input, and an agent that
/// ends on its own finishes writing its files.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Where and for how long the host runs an agent to list its models (T-0078).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingOptions {
	/// The folder that the agent runs in. The host creates it, and puts
	/// nothing in it, so that no project's settings change the models.
	pub folder: PathBuf,

	/// How long a listing may run before the host stops the agent.
	pub limit: Duration,
}

impl ListingOptions {
	/// Listings that run in `folder`, with the default limit.
	#[must_use]
	pub const fn new(folder: PathBuf) -> Self {
		return Self { folder, limit: DEFAULT_LISTING_LIMIT };
	}
}

/// Why a listing gave no models.
#[derive(Debug, Error)]
pub enum ListingError {
	#[error("the plugin failed: {0}")]
	Plugin(#[from] CallError),

	#[error("the plugin does not declare the agent")]
	UnknownAgent,

	#[error("the agent could not start: {0}")]
	Start(#[source] io::Error),

	#[error("the agent wrote a line that is too long for its plugin")]
	LineTooLong,

	#[error("the agent ended before it listed its models")]
	Ended,

	#[error("the agent did not list its models within {limit:?}")]
	TimedOut { limit: Duration },

	#[error("another listing of the agent took its place")]
	Replaced,
}

/// Runs `agent` of `plugin` once, as its driver says, and returns the models
/// and the modes that it offers (T-0078, T-0152).
///
/// The agent starts as for a session, with the host's environment, in the
/// folder of `options`. The host writes the input of the listing, and gives the
/// driver each line of output, to which the driver can answer with more input,
/// until it returns the offer (T-0177). Then the host closes the input, and the
/// agent has a short grace to end on its own before the host kills it.
///
/// A driver keeps one listing for each agent, so the listing holds `turn` while it
/// talks with the driver. It ends without an offer when `replaced` resolves,
/// because another listing took its place.
pub async fn list_models(
	plugin: &Plugin,
	agent: &str,
	environment: &HostEnvironment,
	options: &ListingOptions,
	turn: &Mutex<()>,
	mut replaced: oneshot::Receiver<()>,
) -> Result<AgentOffer, ListingError> {
	let talking = tokio::select! {
		talking = turn.lock() => talking,
		_ = &mut replaced => return Err(ListingError::Replaced),
	};

	let listing = plugin.list_models(agent).await?;
	let launch = plugin
		.driver_launch(agent, &listing.arguments, &listing.environment)
		.ok_or(ListingError::UnknownAgent)?;

	// One directory to create, which takes no time worth a blocking thread.
	std::fs::create_dir_all(&options.folder).map_err(ListingError::Start)?;

	let mut process = AgentProcess::spawn(&launch, &options.folder, environment, None).map_err(ListingError::Start)?;

	process.write(listing.input);

	let reading = async {
		while let Some(line) = process.output.recv().await {
			if line.truncated {
				return Err(ListingError::LineTooLong);
			}

			match plugin.on_listing_output(agent, &line.text).await? {
				Some(ListingAnswer::Write(bytes)) => process.write(bytes),
				Some(ListingAnswer::Offer(offer)) => return Ok(offer),
				None => {}
			}
		}

		return Err(ListingError::Ended);
	};

	let offer = tokio::select! {
		read = timeout(options.limit, reading) => {
			Ok(read.map_err(|_| return ListingError::TimedOut { limit: options.limit })??)
		}
		_ = &mut replaced => Err(ListingError::Replaced),
	};

	drop(talking);
	process.close_input();

	// The output is read to its end, so that an agent that still writes does not wait for the host.
	let ending = async { while process.output.recv().await.is_some() {} };
	let _ = timeout(EXIT_GRACE, ending).await;

	// The other listing can have stored its offer while this agent ended.
	if replaced.try_recv() == Err(TryRecvError::Closed) {
		return Err(ListingError::Replaced);
	}

	return offer;
}
