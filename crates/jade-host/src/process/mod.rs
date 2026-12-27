//! The runner for the programs that the host starts (D-0088).
//!
//! The plugin programs and the capture of the login shell share it. It starts
//! each program in a process group of its own, and ends the whole group at the
//! time limit, at the output limit and when the call is dropped.

pub use self::failure::RunFailure;
pub use self::group::Group;
pub use self::runner::RunLimits;
pub use self::runner::run;
pub use self::runner::run_in_group;

mod failure;
mod group;
mod runner;

#[cfg(test)]
mod tests;
