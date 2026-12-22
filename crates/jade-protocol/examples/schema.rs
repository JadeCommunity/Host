//! Writes the JSON Schema of the protocol to its file in the repository. The
//! devenv task `host:schema` runs it.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
	let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(jade_protocol::schema::SCHEMA_PATH);

	if let Err(error) = std::fs::write(&path, jade_protocol::schema::generate()) {
		let _ = writeln!(std::io::stderr(), "could not write {}: {error}", path.display());

		return ExitCode::FAILURE;
	}

	let _ = writeln!(std::io::stdout(), "wrote {}", path.display());

	return ExitCode::SUCCESS;
}
