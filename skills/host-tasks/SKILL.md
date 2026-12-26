---
name: host-tasks
description: The devenv tasks and tests of the Host repository, and which ones run before a commit and before a pull request. Load before running, changing or adding a task, a check or a test of Host.
---

# Tasks and tests of Host

Run the tasks from the Host repository or from one of its worktrees. Each one exits with an error when its check fails.

## When to run them

- Before each commit, run `devenv tasks run host:commit` (D-0106).
- Before opening or updating a pull request, run the full suite once: `host:format`, `host:lint` and `host:test` (D-0106).
- CI runs the full suite on every pull request and on `main`. Checks must pass without warnings.

## The tasks

- `host:format` checks formatting with `cargo fmt --check`, for the workspace and for each folder of `test-plugins`.
- `host:lint` runs `cargo gc clippy` with warnings denied: for the workspace without features, so that a normal build has no warning, for the workspace with all features, so that the code behind a feature is linted, for `jade-runner` as a component, since it is empty otherwise, and for each folder of `test-plugins`.
- `host:test` runs the full suite for the workspace with all features, so that the tests of the code behind a feature run. cargo-nextest runs each test in its own process and the test binaries side by side, then `cargo gc test --doc` runs the doc-tests, which nextest does not run (T-0086).
- `host:commit` runs the checks of `host:format` and `host:lint`, then, through cargo-nextest, the tests of the crates that changed since its last passing run in this checkout and of the crates that depend on them (nextest's `rdeps()`), and the doc-tests. Every test runs when there is no record of a passing run, as in a new worktree, and when a change reaches outside `crates/` (other than `.DS_Store`, Markdown files at the root and `.github`) or into `jade-runner`, which other crates run. The record is the Git tree of the checkout, in `target/host-commit/passed`. Delete that folder to run every test again.
- `host:runner` builds `jade-runner` for `wasm32-wasip2`, which executes the plugins in JavaScript (D-0112). The C compiler for the engine in it comes from Nix, in the variable `WASI_SDK`. The build of `jade` embeds the runner and stops with a message that names this task when it is missing. `--input profile=release` builds it for a release build of `jade`.
- `host:plugins` runs `host:runner`, and then downloads the default plugins to `target/default-plugins`. `host:lint`, `host:test` and `host:commit` run it first. The build of `jade` downloads what is missing by itself, so a checkout that Cargo made, as the one in Application, needs no task for them. With the archives there, no build needs a network.
- `host:local-plugins` builds `jade` with the plugins of a checkout of Plugins as they are now, for work on both at once. It takes the checkout of the Jade workspace, or that of `--input plugins=<folder>`. From a worktree, give the folder.
- `host:schema` writes the JSON Schema of the host protocol, generated from the types of `jade-protocol`, to `crates/jade-protocol/schema/host-protocol.schema.json`. A test of `jade-protocol` fails while the file differs from the types, so run it after changing a type and commit the file.

## The default plugins

- They come from a release of the Plugins repository, which `crates/jade/default-plugins.toml` pins with its version and the SHA-256 of each archive (D-0110). To take another release, put there its version and the hashes of its `SHA256SUMS`. A build stops when an archive has another hash, and names the plugin.
- `crates/jade-default-plugins` downloads and checks them, for the build script of `jade` and for `host:plugins`.
- The recordings of the agents are in Plugins, and its tests play them in the runner of a revision of Host that it pins. The tests of `jade` only show that the plugins of the release work in this host.

## Test plugins and real agents

- The tests of `jade-runner`, and those of `jade-host` that run a plugin in JavaScript, use the runner that `host:runner` built, so run that task again after a change of the crate.
- The plugin host tests use `test-plugins/behavior`, `test-plugins/driver` and `test-plugins/scripted`, built for `wasm32-wasip2` into `target/test-plugins`. The tests of the driver runtime use the scripted agent of `test-plugins/scripted-agent`, built for the host.
- Under nextest, a setup script in `.config/nextest.toml` builds them once before the tests start. Under `cargo test`, the first test that needs one builds it. Either way they need that target and a few minutes on the first run.
- The same script names `target/component-cache` in `JADE_COMPONENT_CACHE`. The hosts of the tests keep the compiled code of their plugins there, so only the first one compiles them (T-0214). The feature `component-cache` of `jade-host` reads the variable, and only tests turn it on. Without nextest there is no variable, and each test compiles its plugins.
- `cargo gc test --package jade --test real_agent -- --ignored` sends prompts to the real Claude Code through the host, and needs it installed and signed in. Two of its tests list the models of Claude Code and Pi and start Pi on a model with no prompt, so they need Pi installed too.
