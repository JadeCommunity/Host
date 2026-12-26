use jade_protocol::ImageIdentifier;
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
	#[error("the session database has version {found}, and this host knows up to version {supported}")]
	NewerDatabase { found: i64, supported: i64 },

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
