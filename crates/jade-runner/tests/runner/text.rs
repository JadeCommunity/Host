use crate::support::Plugin;

/// The text of the value of `expression`.
async fn evaluate(expression: &str) -> String {
	let mut plugin = Plugin::detecting(&format!("() => String({expression})")).await;

	return plugin.version("pi").await.expect("an answer").expect("a text");
}

#[tokio::test]
async fn text_survives_encoding_and_decoding() {
	assert_eq!(evaluate("new TextEncoder().encode('Añ€😀')").await, "65,195,177,226,130,172,240,159,152,128");
	assert_eq!(evaluate("new TextDecoder().decode(new TextEncoder().encode('Añ€😀'))").await, "Añ€😀");
}

#[tokio::test]
async fn decoder_reads_a_buffer_and_a_part_of_one() {
	assert_eq!(evaluate("new TextDecoder().decode(new Uint8Array([65, 66, 67, 68]).buffer)").await, "ABCD");
	assert_eq!(evaluate("new TextDecoder().decode(new Uint8Array([65, 66, 67, 68]).subarray(1, 3))").await, "BC");
	assert_eq!(evaluate("new TextDecoder().decode()").await, "");
}

#[tokio::test]
async fn stream_keeps_a_character_that_is_not_whole() {
	let expression = "(() => {
		const decoder = new TextDecoder();
		const bytes = new TextEncoder().encode('a😀b');
		return [...bytes].map((byte) => decoder.decode(new Uint8Array([byte]), { stream: true })).join('|') + decoder.decode();
	})()";

	assert_eq!(evaluate(expression).await, "a||||😀|b");
}

#[tokio::test]
async fn bytes_that_are_not_valid_are_replaced_or_refused() {
	assert_eq!(evaluate("new TextDecoder().decode(new Uint8Array([65, 255, 66]))").await, "A\u{fffd}B");
	assert_eq!(
		evaluate(
			"(() => { try { return new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([255])); }
			catch (error) { return error; } })()"
		)
		.await,
		"TypeError: The bytes are not valid UTF-8"
	);
}

#[tokio::test]
async fn mark_of_the_byte_order_is_dropped_unless_the_plugin_keeps_it() {
	assert_eq!(evaluate("new TextDecoder().decode(new Uint8Array([239, 187, 191, 65])).length").await, "1");
	assert_eq!(
		evaluate("new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array([239, 187, 191, 65])).length")
			.await,
		"2"
	);
}

#[tokio::test]
async fn encoding_other_than_utf_8_is_refused() {
	assert_eq!(
		evaluate("(() => { try { return new TextDecoder('latin1'); } catch (error) { return error; } })()").await,
		"RangeError: TextDecoder reads only UTF-8, not latin1"
	);
}
