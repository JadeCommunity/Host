//! The runner as the host uses it: the component, instantiated in wasmtime with
//! the source of a plugin.

#![cfg(not(target_family = "wasm"))]

mod answers;
mod background_programs;
mod changes;
mod errors;
mod loading;
mod log;
mod programs;
mod support;
mod text;
mod timers;
mod values;
mod worktrees;
