use super::database::SessionStore;
use super::error::StoreError;
use jade_protocol::ImageIdentifier;
use jade_protocol::ImageMediaType;
use jade_protocol::SessionIdentifier;
use rusqlite::OptionalExtension;

/// The images of the prompts, apart from the transcripts that name them, so
/// that loading a transcript reads none of them (T-0022). An image goes with
/// its session.
pub(super) const IMAGES_SCHEMA: &str = "
CREATE TABLE images (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	identifier TEXT NOT NULL,
	media_type TEXT NOT NULL,
	bytes BLOB NOT NULL,
	PRIMARY KEY (session, identifier)
) STRICT;
";

/// An image as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredImage {
	pub identifier: ImageIdentifier,
	pub media_type: ImageMediaType,
	pub bytes: Vec<u8>,
}

impl SessionStore {
	/// An image of a session, when the session has it.
	///
	/// # Errors
	///
	/// Fails when the database cannot be read.
	pub fn image(
		&self,
		session: &SessionIdentifier,
		image: &ImageIdentifier,
	) -> Result<Option<StoredImage>, StoreError> {
		let connection = self.lock();

		let stored = connection
			.prepare_cached("SELECT media_type, bytes FROM images WHERE session = ?1 AND identifier = ?2")?
			.query_row([session.as_str(), image.as_str()], |row| {
				return Ok(StoredImage {
					identifier: image.clone(),
					media_type: ImageMediaType::from(row.get::<_, String>(0)?),
					bytes: row.get(1)?,
				});
			})
			.optional()?;

		drop(connection);

		return Ok(stored);
	}
}
