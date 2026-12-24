//! Gives the component a stack that holds the one of JavaScript.

use std::env;
use std::io;
use std::io::Write as _;

/// The engine stops a plugin that recurses at `STACK_BYTES` of `src/engine.rs`.
/// What it calls after its last check, and the runner, need room beyond that.
const STACK_BYTES: u32 = 1024 * 1024;

fn main() -> io::Result<()> {
	let mut cargo = io::stdout().lock();

	writeln!(cargo, "cargo::rerun-if-changed=build.rs")?;

	if env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|family| return family == "wasm") {
		writeln!(cargo, "cargo::rustc-link-arg-cdylib=-zstack-size={STACK_BYTES}")?;
	}

	return Ok(());
}
