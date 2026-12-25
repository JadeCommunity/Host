use super::caller::Caller;
use super::router::MethodFuture;
use super::router::MethodKind;
use super::router::Router;
use jade_protocol::ErrorObject;
use jade_protocol::error_code;
use jade_protocol::method::Method;
use jade_protocol::method::MethodError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::future::Future;

/// A failure of a method that becomes an error object of the response.
pub trait MethodFailure {
	fn into_error_object(self) -> ErrorObject;
}

impl<E> MethodFailure for E
where
	E: MethodError,
{
	fn into_error_object(self) -> ErrorObject {
		return self.to_error_object().unwrap_or_else(|encoding| {
			return ErrorObject::new(
				error_code::INTERNAL_ERROR,
				format!("{self}, and the error cannot be written: {encoding}"),
			);
		});
	}
}

/// Adds the method `M` to `router`, as a command when it changes state and as
/// a query when it does not (D-0041). `call` runs with a clone of `state` and
/// the decoded parameters.
#[must_use]
pub fn add_method<M, S, F, Fut, E>(router: Router, state: &S, call: F) -> Router
where
	M: Method,
	M::Parameters: Send + 'static,
	M::Result: Send + 'static,
	S: Clone + Send + Sync + 'static,
	F: Fn(S, M::Parameters) -> Fut + Copy + Send + Sync + 'static,
	Fut: Future<Output = Result<M::Result, E>> + Send + 'static,
	E: MethodFailure,
{
	return add_method_with_caller::<M, _, _, _, _>(router, state, move |state, parameters, _| {
		return call(state, parameters);
	});
}

/// Like [`add_method`], for a method that needs to know which client calls
/// it: `call` also gets the [`Caller`].
#[must_use]
pub fn add_method_with_caller<M, S, F, Fut, E>(router: Router, state: &S, call: F) -> Router
where
	M: Method,
	M::Parameters: Send + 'static,
	M::Result: Send + 'static,
	S: Clone + Send + Sync + 'static,
	F: Fn(S, M::Parameters, Caller) -> Fut + Copy + Send + Sync + 'static,
	Fut: Future<Output = Result<M::Result, E>> + Send + 'static,
	E: MethodFailure,
{
	let state = state.clone();

	let handler = move |caller: Caller, parameters: Option<Value>| -> MethodFuture {
		let state = state.clone();

		return Box::pin(async move {
			let parameters = decode::<M::Parameters>(parameters)?;
			let result = call(state, parameters, caller)
				.await
				.map_err(MethodFailure::into_error_object)?;

			return encode(&result);
		});
	};

	if M::CHANGES_STATE {
		return router.method(M::NAME.to_owned(), MethodKind::Command, handler);
	}

	return router.method(M::NAME.to_owned(), MethodKind::Query, handler);
}

/// Reads the parameters of a request.
pub(super) fn decode<T>(parameters: Option<Value>) -> Result<T, ErrorObject>
where
	T: DeserializeOwned,
{
	let invalid = |message: String| return ErrorObject::new(error_code::INVALID_PARAMS, message);
	let parameters = parameters.ok_or_else(|| return invalid("the method needs parameters".to_owned()))?;

	return serde_json::from_value(parameters).map_err(|error| return invalid(error.to_string()));
}

/// Writes the result of a method.
pub fn encode(result: &impl Serialize) -> Result<Value, ErrorObject> {
	return serde_json::to_value(result).map_err(|error| {
		return ErrorObject::new(error_code::INTERNAL_ERROR, format!("the result cannot be written: {error}"));
	});
}
