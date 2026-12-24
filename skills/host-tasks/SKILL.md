---
name: host-tasks
description: The devenv tasks and tests of the Host repository, and which ones run before a commit and before a pull request. Load before running, changing or adding a task, a check or a test of Host.
---

# Tasks and tests of Host

Run the tasks from the Host repository or from one of its worktrees. Each one exits with an error when its check fails.

## When to run them

- Before each commit, run `devenv tasks run host:commit` (D-0106).
- Before opening or updating a pull request, run the full suite once: `host:format`, `host:lint` and `host:test`, which include the headless checks (D-0106).
- CI runs the full suite on every pull request and on `main`. Checks must pass without warnings.

## The tasks

- `host:format` checks formatting with `cargo fmt --check`, for the workspace and for each folder of `test-plugins`.
- `host:lint` runs `cargo gc clippy` with warnings denied: for the workspace without features, so that a normal build has no warning, for the workspace with all features, so that the code behind a feature is linted, for `jade-runner` as a component, since it is empty otherwise, and for each folder of `test-plugins`.
- `host:test` runs the full suite for the workspace with all features, so that the tests of the code behind a feature run. cargo-nextest runs each test in its own process and the test binaries side by side, then `cargo gc test --doc` runs the doc-tests, which nextest does not run (T-0086).
- `host:commit` runs the checks of `host:format` and `host:lint`, then, through cargo-nextest, the tests of the crates that changed since its last passing run in this checkout and of the crates that depend on them (nextest's `rdeps()`), and the doc-tests. Every test runs when there is no record of a passing run, as in a new worktree, and when a change reaches outside `crates/` (other than `.DS_Store`, Markdown files at the root and `.github`) or into a plugin crate or `jade-runner`, whose files other crates read. The record is the Git tree of the checkout, in `target/host-commit/passed`. Delete that folder to run every test again.
- `host:plugins` builds, for `wasm32-wasip2`, the components of the default plugins that `crates/jade/default-plugins.toml` lists, and `jade-runner`, which executes the plugins in JavaScript (D-0112). The C compiler for the engine in it comes from Nix, in the variable `WASI_SDK`. The build of `jade` embeds them in the binary and stops with a message that names this task when one is missing. `host:lint`, `host:test`, `host:commit` and `host:run` run it first. `--input profile=release` builds them for a release build of `jade`. To add a default plugin, add an entry to that file.
- `host:schema` writes the JSON Schema of the host protocol, generated from the types of `jade-protocol`, to `crates/jade-protocol/schema/host-protocol.schema.json`. A test of `jade-protocol` fails while the file differs from the types, so run it after changing a type and commit the file.
- `host:run` builds `jade-desktop` and `jade` into `target/debug`, then runs `jade-desktop`.

## Test plugins and real agents

- The tests of `jade-runner`, and those of `jade-host` that run a plugin in JavaScript, use the runner that `host:plugins` built, so run that task again after a change of the crate.
- The plugin host tests use `test-plugins/behavior`, `test-plugins/driver` and `test-plugins/scripted`, built for `wasm32-wasip2` into `target/test-plugins`. The tests of the driver runtime use the scripted agent of `test-plugins/scripted-agent`, built for the host.
- Under nextest, a setup script in `.config/nextest.toml` builds them once before the tests start. Under `cargo test`, the first test that needs one builds it. Either way they need that target and a few minutes on the first run.
- `cargo gc test --package jade --test real_agent -- --ignored` sends prompts to the real Claude Code through the host, and needs it installed and signed in. Two of its tests list the models of Claude Code and Pi and start Pi on a model with no prompt, so they need Pi installed too.
