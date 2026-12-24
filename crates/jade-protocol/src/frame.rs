use crate::RequestIdentifier;
use std::io;
use thiserror::Error;
#[cfg(feature = "framing")]
use tokio::io::AsyncRead;
#[cfg(feature = "framing")]
use tokio::io::AsyncReadExt;
#[cfg(feature = "framing")]
use tokio::io::AsyncWrite;
#[cfg(feature = "framing")]
use tokio::io::AsyncWriteExt;

/// The size of a frame's header: four bytes of payload length, then one byte
/// of kind.
pub const HEADER_LENGTH: usize = 5;

/// The largest payload that a frame carries.
///
/// Limits per message and per
/// stream come with streams in M-0002. Until then this one keeps a peer from
/// making the other allocate without bound. A longer update of a subscription
/// travels in parts ([`crate::SubscriptionUpdatePart`]).
pub const MAXIMUM_PAYLOAD_LENGTH: usize = 16 * 1024 * 1024;

/// How much of a payload that is too long is kept, to find the identifier of
/// its request. A client writes that near the beginning.
#[cfg(feature = "framing")]
const BEGINNING_LENGTH: usize = 4 * 1024;

#[cfg(feature = "framing")]
const TEXT_KIND: u8 = 0;
#[cfg(feature = "framing")]
const BINARY_KIND: u8 = 1;

/// One frame (D-0053). Local sockets frame their data like WebSocket does, so
/// both transports carry the same two kinds.
///
/// On the wire a frame is the payload length as a big-endian `u32`, the kind
/// as one byte (0 for text, 1 for binary), and the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
	/// A JSON-RPC 2.0 message as UTF-8 text.
	Text(String),

	/// Bytes of a stream. No stream exists yet, so hosts refuse this kind.
	Binary(Vec<u8>),
}

impl Frame {
	/// The length of the payload when it is longer than
	/// [`MAXIMUM_PAYLOAD_LENGTH`]. No transport carries such a frame, so the side
	/// that made it answers for it with [`ErrorObject::message_too_long`]. A
	/// client that queues it instead loses its connection, and loses it again
	/// each time that it repeats the request.
	///
	/// [`ErrorObject::message_too_long`]: crate::ErrorObject::message_too_long
	#[must_use]
	pub const fn excessive_length(&self) -> Option<usize> {
		let length = match self {
			Self::Text(text) => text.len(),
			Self::Binary(bytes) => bytes.len(),
		};

		if length > MAXIMUM_PAYLOAD_LENGTH {
			return Some(length);
		}

		return None;
	}
}

/// A failure to read or write a frame.
#[derive(Debug, Error)]
pub enum FrameError {
	/// The transport failed, or ended in the middle of a frame.
	#[error("the transport failed: {0}")]
	Io(#[from] io::Error),

	/// The frame's payload is longer than [`MAXIMUM_PAYLOAD_LENGTH`]. A payload
	/// that arrived was read and dropped, and nothing was written of one to
	/// write, so the next frame can follow.
	#[error("a frame of {length} bytes is longer than the {maximum} bytes allowed")]
	TooLong {
		length: usize,
		maximum: usize,

		/// The identifier of the request in a frame that arrived, when the
		/// beginning of the payload has one.
		request: Option<RequestIdentifier>,
	},

	/// The kind byte is not one that this protocol defines. The payload was
	/// read, so the next frame can follow.
	#[error("{kind} is not a frame kind")]
	UnknownKind { kind: u8 },

	/// A text frame's payload is not UTF-8. The payload was read, so the next
	/// frame can follow.
	#[error("a text frame does not hold UTF-8")]
	InvalidText,
}

impl FrameError {
	/// Whether the stream is still at a frame boundary, so that the reader can
	/// go on with the next frame.
	#[must_use]
	pub const fn is_recoverable(&self) -> bool {
		return !matches!(self, Self::Io(_));
	}
}

/// Reads one frame. Returns `None` when the peer closed the stream between
/// two frames.
///
/// This is not safe to cancel: a read that another future interrupts can lose
/// bytes of a frame.
///
/// # Errors
///
/// Returns an error when the transport fails, when the stream ends inside a
/// frame, when the frame is too long, or when its kind or text is not valid. A
/// frame that is too long is read to its end first, and takes no memory.
#[cfg(feature = "framing")]
pub async fn read_frame<R>(reader: &mut R) -> Result<Option<Frame>, FrameError>
where
	R: AsyncRead + Unpin,
{
	let mut header = [0_u8; HEADER_LENGTH];

	let first = reader.read(&mut header[..1]).await?;

	if first == 0 {
		return Ok(None);
	}

	reader.read_exact(&mut header[1..]).await?;

	let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;

	if length > MAXIMUM_PAYLOAD_LENGTH {
		let request = drop_payload(reader, length).await?;

		return Err(FrameError::TooLong { length, maximum: MAXIMUM_PAYLOAD_LENGTH, request });
	}

	let mut payload = vec![0_u8; length];
	reader.read_exact(&mut payload).await?;

	return match header[4] {
		TEXT_KIND => String::from_utf8(payload)
			.map(|text| Some(Frame::Text(text)))
			.map_err(|_| FrameError::InvalidText),
		BINARY_KIND => Ok(Some(Frame::Binary(payload))),
		kind => Err(FrameError::UnknownKind { kind }),
	};
}

/// Reads a payload of `length` bytes, which is too long, and keeps only the
/// identifier of its request.
#[cfg(feature = "framing")]
async fn drop_payload<R>(reader: &mut R, length: usize) -> io::Result<Option<RequestIdentifier>>
where
	R: AsyncRead + Unpin,
{
	let mut beginning = [0_u8; BEGINNING_LENGTH];
	reader.read_exact(&mut beginning).await?;

	let rest = (length - BEGINNING_LENGTH) as u64;
	let dropped = tokio::io::copy(&mut reader.take(rest), &mut tokio::io::sink()).await?;

	if dropped < rest {
		return Err(io::ErrorKind::UnexpectedEof.into());
	}

	return Ok(RequestIdentifier::at_the_beginning_of(&beginning));
}

/// Writes one frame and flushes it.
///
/// # Errors
///
/// Returns an error when the frame is too long or the transport fails.
#[cfg(feature = "framing")]
pub async fn write_frame<W>(writer: &mut W, frame: &Frame) -> Result<(), FrameError>
where
	W: AsyncWrite + Unpin,
{
	let (kind, payload) = match frame {
		Frame::Text(text) => (TEXT_KIND, text.as_bytes()),
		Frame::Binary(bytes) => (BINARY_KIND, bytes.as_slice()),
	};

	let length = u32::try_from(payload.len())
		.ok()
		.filter(|length| *length as usize <= MAXIMUM_PAYLOAD_LENGTH)
		.ok_or(FrameError::TooLong { length: payload.len(), maximum: MAXIMUM_PAYLOAD_LENGTH, request: None })?;

	let mut buffer = Vec::with_capacity(HEADER_LENGTH + payload.len());
	buffer.extend_from_slice(&length.to_be_bytes());
	buffer.push(kind);
	buffer.extend_from_slice(payload);

	writer.write_all(&buffer).await?;
	writer.flush().await?;

	return Ok(());
}
