#![doc = include_str!("../README.md")]
#![cfg(target_family = "wasm")]

mod background_programs;
mod changes;
mod component;
mod console;
mod engine;
mod failure;
mod programs;
mod rejections;
mod text;
mod timers;
mod values;
mod worktrees;
