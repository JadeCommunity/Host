//! Images for the tests, made by hand. They have a header and no pixels, which
//! is all that the host reads.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::Value;
use serde_json::json;

/// A PNG of this size, with `padding` bytes after its header.
pub fn png(width: u32, height: u32, padding: usize) -> Vec<u8> {
	let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();

	bytes.extend_from_slice(&width.to_be_bytes());
	bytes.extend_from_slice(&height.to_be_bytes());
	bytes.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
	bytes.resize(bytes.len() + padding, 0);

	return bytes;
}

/// A JPEG of this size. With an `orientation`, its metadata says how a viewer
/// turns it.
pub fn jpeg(width: u16, height: u16, orientation: Option<u8>) -> Vec<u8> {
	let mut bytes = b"\xff\xd8".to_vec();

	if let Some(orientation) = orientation {
		// A segment with a TIFF of one field, the orientation.
		bytes.extend_from_slice(b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
		bytes.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0]);
	}

	bytes.extend_from_slice(b"\xff\xc0\0\x0b\x08");
	bytes.extend_from_slice(&height.to_be_bytes());
	bytes.extend_from_slice(&width.to_be_bytes());
	bytes.extend_from_slice(b"\x01\x01\x11\0\xff\xd9");

	return bytes;
}

/// A GIF of this size.
pub fn gif(width: u16, height: u16) -> Vec<u8> {
	let mut bytes = b"GIF89a".to_vec();

	bytes.extend_from_slice(&width.to_le_bytes());
	bytes.extend_from_slice(&height.to_le_bytes());
	bytes.extend_from_slice(b"\0\0\0;");

	return bytes;
}

/// A WebP of this size.
pub fn webp(width: u32, height: u32) -> Vec<u8> {
	let mut bytes = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();

	bytes.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
	bytes.extend_from_slice(&(height - 1).to_le_bytes()[..3]);

	return bytes;
}

/// The block of a prompt with an image.
pub fn image(media_type: &str, bytes: &[u8]) -> Value {
	return json!({ "type": "image", "mediaType": media_type, "data": BASE64_STANDARD.encode(bytes) });
}

/// The block of a prompt with a text.
pub fn text(text: &str) -> Value {
	return json!({ "type": "text", "text": text });
}
