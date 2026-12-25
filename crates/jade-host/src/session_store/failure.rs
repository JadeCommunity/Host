use super::error::StoreError;
use crate::socket::MethodFailure;
use jade_protocol::ErrorObject;
use jade_protocol::error_code;
use jade_protocol::method::MethodError;
use thiserror::Error;

/// Why a method that uses the database failed: the host refused the request with
/// one of the method's own errors, or the database failed.
#[derive(Debug, Error)]
pub enum RequestFailure<E>
where
	E: MethodError,
{
	/// A reason that the method declares, which the client can act on.
	#[error(transparent)]
	Rejected(E),

	#[error(transparent)]
	Store(#[from] StoreError),
}

impl<E> RequestFailure<E>
where
	E: MethodError,
{
	/// The host refused the request for `reason`.
	pub(crate) fn rejected(reason: impl Into<E>) -> Self {
		return Self::Rejected(reason.into());
	}
}

impl<E> MethodFailure for RequestFailure<E>
where
	E: MethodError,
{
	fn into_error_object(self) -> ErrorObject {
		return match self {
			Self::Rejected(error) => error.into_error_object(),
			Self::Store(error) => ErrorObject::new(error_code::INTERNAL_ERROR, error.to_string()),
		};
	}
}
