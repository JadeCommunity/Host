# Prototypes of 2026-12-22

Throwaway code behind D-0111 and D-0112. Nothing here is meant to be merged, and none of it follows the rules of the repository.

- `interface` is the application on NSH: the list of sessions, a streamed conversation and a terminal, with `jade-client` behind a Rust module. It ran against `scripted_host.rs`, an example of `jade-host` that serves the scripted agent of `test-plugins`.
- `runner` is QuickJS in a Rust crate for `wasm32-wasip2`, a plugin in TypeScript with Effect 4, and a small host on wasmtime 51.0.1 that measures it.
- `plugin-panel` runs the client side of a plugin in an engine of its own inside an application on NSH, and tries what the plugin can reach.
