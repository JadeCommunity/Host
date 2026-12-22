//! The bridge between the TSX interface and `jade-client`. It keeps the connection to the host, and gives TSX read-only
//! signals of plain rows.

use nsh_core::prelude::*;

mod host;
mod shell;

pub use self::host::ConnectionReading;
pub use self::host::Host;
pub use self::host::SessionRow;
pub use self::host::TranscriptReading;
pub use self::host::TranscriptRow;
pub use self::shell::Shell;

/// What the crate exports to TSX.
#[native_module("jade-interface-native")]
fn native(registry: &mut Registry) {
	registry.module::<Host>().class::<Shell>();
}
