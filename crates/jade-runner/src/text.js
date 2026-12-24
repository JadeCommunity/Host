// TextEncoder and TextDecoder, for UTF-8 only. text.rs calls this function with the two conversions, which Rust does.
(encode, decode) => {
	const labels = ["utf-8", "utf8", "unicode-1-1-utf-8"];

	const view = (input) => {
		if (input === undefined) return new Uint8Array();
		if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
		return new Uint8Array(input);
	};

	const join = (first, second) => {
		if (first.length === 0) return second;

		const joined = new Uint8Array(first.length + second.length);
		joined.set(first);
		joined.set(second, first.length);
		return joined;
	};

	globalThis.TextEncoder = class TextEncoder {
		get encoding() {
			return "utf-8";
		}

		encode(text = "") {
			return encode(String(text));
		}
	};

	globalThis.TextDecoder = class TextDecoder {
		#fatal;
		#ignoreBOM;
		// The bytes of a character that the last call did not have whole, and whether the text began.
		#rest = new Uint8Array();
		#began = false;

		constructor(label = "utf-8", { fatal = false, ignoreBOM = false } = {}) {
			if (!labels.includes(String(label).trim().toLowerCase())) {
				throw new RangeError(`TextDecoder reads only UTF-8, not ${label}`);
			}

			this.#fatal = Boolean(fatal);
			this.#ignoreBOM = Boolean(ignoreBOM);
		}

		get encoding() {
			return "utf-8";
		}

		get fatal() {
			return this.#fatal;
		}

		get ignoreBOM() {
			return this.#ignoreBOM;
		}

		decode(input, { stream = false } = {}) {
			const bytes = join(this.#rest, view(input));
			const decoded = decode(bytes, this.#fatal, Boolean(stream));
			const hadBegun = this.#began;

			this.#rest = new Uint8Array();
			this.#began = false;

			if (decoded === undefined) throw new TypeError("The bytes are not valid UTF-8");

			const [text, rest] = decoded;

			if (stream) {
				this.#rest = bytes.slice(bytes.length - rest);
				this.#began = hadBegun || text !== "";
			}

			return !hadBegun && !this.#ignoreBOM && text.startsWith("\uFEFF") ? text.slice(1) : text;
		}
	};
}
