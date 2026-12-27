use super::source::PluginOrigin;
use semver::Version;
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;

/// A failure to read or validate a plugin manifest.
#[derive(Debug, Error)]
pub enum ManifestError {
	/// The file could not be read.
	#[error("cannot read the manifest {}: {source}", path.display())]
	Read {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	/// The file is not valid TOML, has an unknown key or a value of the wrong
	/// type. `detail` shows the key and the line.
	#[error("invalid manifest:\n{detail}")]
	Parse { detail: String },

	/// The value of `key` is not valid.
	#[error("invalid manifest: {key}: {reason}")]
	Invalid { key: String, reason: String },
}

impl ManifestError {
	pub(super) fn invalid(key: impl Into<String>, reason: impl Into<String>) -> Self {
		return Self::Invalid { key: key.into(), reason: reason.into() };
	}
}

/// The reason a plugin did not load. `jade status` shows it.
#[derive(Debug, Error)]
pub enum LoadError {
	/// The manifest could not be read or is not valid.
	#[error(transparent)]
	Manifest(#[from] ManifestError),

	/// The manifest targets a host API version that the host does not support.
	#[error("the plugin targets host API version {requested}, and the host supports {supported}")]
	UnsupportedHostAPI { requested: Version, supported: String },

	/// Another plugin already has the identifier.
	#[error("the identifier {identifier} is already used by the plugin from {origin}")]
	DuplicateIdentifier { identifier: String, origin: PluginOrigin },

	/// The component file could not be read.
	#[error("cannot read the component {}: {source}", path.display())]
	ReadComponent {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	/// The component is not a valid WebAssembly component.
	#[error("cannot compile the component {}: {detail}", path.display())]
	CompileComponent { path: PathBuf, detail: String },

	/// The `server.js` could not be read, or is not text in UTF-8.
	#[error("cannot read the server {}: {source}", path.display())]
	ReadServer {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	/// A file that an agent names could not be read, or not be written for the
	/// agent.
	#[error("cannot give the agent its file {}: {source}", path.display())]
	AgentFile {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	/// The host was started without a folder for the files of the agents of
	/// default plugins.
	#[error("this host has no folder for the files of an agent")]
	NoFolderForAgentFiles,

	/// The host was started without the runner of plugins in JavaScript.
	#[error("this host does not run plugins with a server in JavaScript")]
	NoRunner,

	/// The runner of plugins in JavaScript does not compile or link.
	#[error("the runner of plugins in JavaScript does not start: {detail}")]
	Runner { detail: String },

	/// The component imports a host interface that its manifest does not declare.
	#[error("the component imports the interface {interface}, which its manifest does not declare")]
	UndeclaredInterface { interface: String },

	/// The component imports something that the host does not provide.
	#[error("the component imports {import}, which the host does not provide")]
	UnknownImport { import: String },

	/// The component does not export an interface that the host calls, such
	/// as `agents`, or one that its manifest declares, such as `driver`.
	#[error("the component does not export the interface {interface}: {detail}")]
	MissingExport { interface: String, detail: String },

	/// The host could not link the interfaces that the manifest declares.
	#[error("cannot link the interfaces of the plugin: {detail}")]
	Link { detail: String },
}

/// A failure of a call into a plugin.
#[derive(Debug, Error)]
pub enum CallError {
	/// The plugin has a manifest, and neither a server nor a component.
	#[error("the plugin {identifier} has no code")]
	NoCode { identifier: String },

	/// Somebody turned the plugin off, so it runs nothing (T-0246).
	#[error("the plugin {identifier} is off")]
	Off { identifier: String },

	/// The plugin's manifest does not declare a driver (`exports`).
	#[error("the plugin {identifier} has no driver")]
	NoDriver { identifier: String },

	/// The driver returned an action that the host refuses, such as an update
	/// that does not decode (D-0080). `position` counts the actions of the
	/// list from 1. The host refuses the whole list. The call itself ended, so
	/// the host keeps the instance.
	#[error("the host refuses the action {action} at position {position} that the plugin {plugin} returned: {reason}")]
	InvalidAction { plugin: String, action: &'static str, position: usize, reason: String },

	/// The driver returned a launch that the host refuses, such as a variable
	/// whose name is not valid. The host keeps the instance.
	#[error("the plugin {plugin} returned a launch that the host refuses: {reason}")]
	InvalidLaunch { plugin: String, reason: String },

	/// The driver returned what an agent offers, and it does not decode as
	/// `AgentOffer` (T-0078). The host keeps the instance.
	#[error("the plugin {plugin} returned an offer that the host refuses: {reason}")]
	InvalidOffer { plugin: String, reason: String },

	/// The call ran longer than its limit by the clock, and the host cancelled
	/// it. The limit counts the time the call spends waiting, for a program or
	/// a WASI function, as well as the time it computes. The host discards the
	/// instance.
	#[error("the call ran longer than {limit:?} and was cancelled")]
	TimeLimit { limit: Duration },

	/// The plugin asked for more memory than its limit allows.
	#[error("the plugin asked for more than {limit} bytes of memory")]
	MemoryLimit { limit: usize },

	/// The instance could not be created.
	#[error("cannot create the instance: {detail}")]
	Instantiate { detail: String },

	/// The call trapped or returned an error. The host drops the instance.
	#[error("the call failed: {detail}")]
	Trapped { detail: String },

	/// The `server.js` of the plugin did not load: it does not parse, it threw,
	/// or it does not export what the host calls. `stack` says where. The next
	/// call loads it again.
	#[error("its server.js does not load: {message}")]
	Load { message: String, stack: String },

	/// The JavaScript of the plugin threw, never answered, or returned a value
	/// that does not fit the host API. `stack` says where, when it is known. The
	/// call itself ended, so the host keeps the instance.
	#[error("{message}")]
	Thrown { message: String, stack: String },
}

impl CallError {
	/// Whether the host dropped the instance that ran the call because of this
	/// error. What the instance kept in memory, such as the state of the
	/// sessions it drove, is then gone, and the next call starts a fresh
	/// instance.
	#[must_use]
	pub const fn discards_instance(&self) -> bool {
		return matches!(
			self,
			Self::TimeLimit { .. }
				| Self::MemoryLimit { .. }
				| Self::Instantiate { .. }
				| Self::Trapped { .. }
				| Self::Load { .. }
		);
	}

	/// Where in its JavaScript the plugin failed, with a line for each function
	/// and the causes of the error. The message is for a person, and this is for
	/// the author of the plugin.
	#[must_use]
	pub const fn stack(&self) -> Option<&str> {
		return match self {
			Self::Load { stack, .. } | Self::Thrown { stack, .. } => Some(stack.as_str()),
			_ => None,
		};
	}
}

/// A failure to start the plugin host.
#[derive(Debug, Error)]
pub enum PluginHostError {
	/// The folder of plugins could not be read.
	#[error("cannot read the plugin folder {}: {source}", path.display())]
	ReadDirectory {
		path: PathBuf,
		#[source]
		source: io::Error,
	},

	/// wasmtime could not create its engine.
	#[error("cannot create the WebAssembly engine: {detail}")]
	Engine { detail: String },
}
