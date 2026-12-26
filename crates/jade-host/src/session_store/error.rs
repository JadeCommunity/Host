use jade_protocol::ImageIdentifier;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use thiserror::Error;

/// A failure of the session database.
#[derive(Debug, Error)]
pub enum StoreError {
	/// The database file could not be opened or prepared.
	#[error("the session database {}: {source}", path.display())]
	Open {
		path: PathBuf,
		#[source]
		source: rusqlite::Error,
	},

	/// A newer host made the database, and this one does not know its tables.
	#[error(
		"the session database has version {found}, and this host knows up to version {supported}. \
		 Install a newer jade{}",
		way_back(copy.as_deref())
	)]
	NewerDatabase {
		found: i64,
		supported: i64,

		/// The newest copy that this host can open.
		copy: Option<PathBuf>,
	},

	/// The host could not copy the database before a migration, so it left it as it
	/// was.
	#[error(
		"the session database {} stays at version {version}, because it could not be copied before the change to a \
		 newer version: {source}",
		path.display()
	)]
	Copy {
		path: PathBuf,
		version: i64,
		#[source]
		source: io::Error,
	},

	/// The migrations of a database failed, so it has none of them.
	#[error(
		"the session database stays at version {version}, because the change to version {supported} failed: {source}. \
		 An older jade can still open it, and the copy from before the change is {}",
		copy.display()
	)]
	Migration {
		version: i64,
		supported: i64,
		copy: PathBuf,
		#[source]
		source: rusqlite::Error,
	},

	/// The transcript or the queue names an image that the database does not have,
	/// as after a write that failed.
	#[error("the session database has no image {0}")]
	MissingImage(ImageIdentifier),

	/// The conversation of a session could not be read. The host leaves what the
	/// database has as it is, and reads it again the next time.
	#[error("the host could not read the session {title:?}, and left it as it is: {source}")]
	UnreadSession {
		/// Its title, or its identifier when it has none.
		title: String,

		source: Box<Self>,
	},

	#[error("the session database: {0}")]
	Database(#[from] rusqlite::Error),

	/// The database holds JSON that does not decode, or a value that does not
	/// encode.
	#[error("the session database holds a value that is not valid: {0}")]
	InvalidValue(#[from] serde_json::Error),
}

impl StoreError {
	/// The number that SQLite gives the failure, or 0 when it is not one of SQLite.
	#[must_use]
	pub fn code(&self) -> i32 {
		return match self {
			Self::UnreadSession { source, .. } => source.code(),
			Self::Database(source) | Self::Open { source, .. } | Self::Migration { source, .. } => {
				source.sqlite_extended_error_code().unwrap_or_default()
			}
			_ => 0,
		};
	}
}

/// What a person can do besides installing a newer host.
fn way_back(copy: Option<&Path>) -> String {
	return copy.map_or_default(|copy| {
		return format!(
			", or put the copy {} in the place of the database, without what came after it (see README.md of Host)",
			copy.display()
		);
	});
}
