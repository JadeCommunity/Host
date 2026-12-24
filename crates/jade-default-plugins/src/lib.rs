//! Gets the default plugins that the `jade` binary carries (D-0084).
//!
//! They come from a release of the Plugins repository (D-0110). `default-plugins.toml` of the crate `jade` pins it with a
//! version and the SHA-256 of the archive of each plugin, which [`Release`] reads. [`Archives`] finds an archive in a folder
//! of the target directory, or downloads it to there, and gives it only with the hash that the file pins. So a build needs
//! a network once for each release.
//!
//! The build script of `jade` uses this crate, so that every build of `jade` gets the plugins by itself, also the one of
//! Application, which builds the checkout of Cargo. The program of this crate downloads them ahead of a build.

pub use self::archives::Archives;
pub use self::error::Error;
pub use self::release::PinnedPlugin;
pub use self::release::Release;
pub use self::unpack::unpack;

mod archives;
mod error;
mod release;
mod unpack;

#[cfg(test)]
mod tests;
