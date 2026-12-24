use crate::session_store::StoreError;
use crate::socket::MethodFailure;
use jade_protocol::ErrorObject;
use jade_protocol::SessionReadImageError;
use jade_protocol::error_code;
use jade_protocol::method::reason::ImageNotFound;
use jade_protocol::method::reason::SessionNotFound;
use thiserror::Error;

/// Why `session/read_image` failed: the host has no such image, or the
/// database failed.
#[derive(Debug, Error)]
pub enum ReadImageFailure {
	/// A reason that the method declares, which the client can act on.
	#[error(transparent)]
	Rejected(SessionReadImageError),

	#[error(transparent)]
	Store(#[from] StoreError),
}

impl From<SessionNotFound> for ReadImageFailure {
	fn from(reason: SessionNotFound) -> Self {
		return Self::Rejected(reason.into());
	}
}

impl From<ImageNotFound> for ReadImageFailure {
	fn from(reason: ImageNotFound) -> Self {
		return Self::Rejected(reason.into());
	}
}

impl MethodFailure for ReadImageFailure {
	fn into_error_object(self) -> ErrorObject {
		return match self {
			Self::Rejected(error) => error.into_error_object(),
			Self::Store(error) => ErrorObject::new(error_code::INTERNAL_ERROR, error.to_string()),
		};
	}
}
