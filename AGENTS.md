# Host

The Jade host and its command line, written in Rust. It is one of the repositories of the Jade workspace, and it was named Desktop until D-0110. The workspace rules are in `../AGENTS.md`.

`crates/jade-desktop` is the earlier desktop application, on Rune. The Application repository replaces it (D-0111). Until that is done it still builds and its tests run, and it gets no new features. Its texts name devenv tasks that are gone, such as `desktop:icons` and `desktop:headless`.

## Language

- Write code, identifiers, comments, commit messages, file names and documentation in English.

## Markdown

- Load the humanizer skill (`.agents/skills/humanizer`, from https://github.com/blader/humanizer) before writing or editing Markdown: documentation, decisions, pull request descriptions and comments in files.

## Naming

- Never abbreviate words in names of things the project defines: variables, functions, types, modules, files and directories.
- Use full words: `configuration` not `conf`, `application` not `app`, `response` not `res`, `request` not `req`, `error` not `err`, `context` not `ctx`, `repository` not `repo`, `database` not `db`, `identifier` not `id`, `message` not `msg`, `temporary` not `tmp`, `index` not `idx`, `count` not `cnt`, `buffer` not `buf`, `information` not `info`, `utilities` not `utils`.
- Names required by a language, tool or protocol keep their spelling, such as `impl`, `fmt`, `HTTP` and `URL`.

## Code

- Write idiomatic code for the language in use: its naming conventions, layout, error handling and standard tooling.
- Prefer composition over inheritance. Build behaviour from small units and shared interfaces.
- Borrow instead of copying. Avoid unnecessary allocations. Reserve capacity when the size is known.
- Ask before adding complex or unusual code for small performance gains.
- Do not silence warnings. Fix them. If a suppression is unavoidable, keep its scope narrow and explain it in a comment.
- Add comments only where they explain a non-obvious decision, invariant or workaround. Do not restate the code.
- Separate logical groups within a function with blank lines.

## Rust

- Run Cargo through cargo gc: `cargo gc build`, `cargo gc test`, `cargo gc clippy`, and so on. It removes the build artefacts that no recent build used, and `.cargo/config.toml` caps each profile directory at 20G. Do not run `cargo clean` to free space.
- Load the rust-best-practices skill (`.agents/skills/rust-best-practices`, from https://github.com/apollographql/skills) before writing or reviewing Rust.
- Use idiomatic Rust: `Result` and the `?` operator for errors, `thiserror` for library error types, iterators instead of index loops, and explicit lifetimes only where elision does not apply.
- The toolchain is stable, with a nightly rustfmt for the unstable options in `.rustfmt.toml`, such as `imports_granularity`. Format with `cargo fmt`; clippy runs as a git hook.
- Configure lints in the root `Cargo.toml` of every workspace, and keep them exactly like this:

  ```toml
  [workspace.lints.clippy]
  needless_return = "allow"

  nursery = { level = "warn", priority = -1 }
  pedantic = { level = "warn", priority = -1 }

  [workspace.lints.rust]
  unsafe_code = "forbid"
  ```

- Every member crate opts in with `[lints] workspace = true` in its own `Cargo.toml`. Without it the workspace lints do not apply, and Cargo warns `missing [lints] to inherit [workspace.lints]`. Check for that warning and fix it.
- Do not write `unsafe` code. `unsafe_code` is forbidden, so the build fails on any `unsafe` block. Ask before adding a dependency or a change that needs `unsafe`.
- Fix `pedantic` and `nursery` warnings instead of allowing them. The clippy git hook denies warnings, so these lints block commits. If one must be allowed, put a narrow `#[allow(clippy::...)]` on the item, with a comment that says why. Do not allow a lint for a whole crate without asking.

## Layout

- Group code into folders whose names say what they contain. Keep one concern per module.
- Example: `configuration/mod.rs` re-exports the module's public items, `configuration/error.rs` defines its errors, `configuration/database.rs` holds database configuration.

## Tooling

- Run project tools through devenv: `devenv shell -- <command>`, or `devenv tasks run <task>` for reusable commands.
- Reusable commands are devenv tasks (decision D-0008 in the Jade planning database). Do not add another task runner or package manager.
- Generated files (`.editorconfig`, `.rustfmt.toml`, `.pi/mcp.json`, `.pi/extensions/`, `.agents/skills/`) come from the profile that `devenv.yaml` imports from the Nix repository (`github:JadeCommunity/Nix`). Change the profile there, not the generated files. They are ignored by git.
- Skills are installed by devenv tasks with `bunx skills add`, outside CI only (T-0090). Their versions are pinned in `skills-lock.json`, which is committed.

## Tasks

Run these from the Host repository or from one of its worktrees. Each one exits with an error when its check fails.

A task script lives inside `devenv.nix`, not in a separate file. A task takes its arguments with `--input name=value`, which arrive as JSON in `$DEVENV_TASK_INPUT`.

- `devenv tasks run host:format`: checks formatting with `cargo fmt --check`, for the workspace and for each folder of `test-plugins`.
- `devenv tasks run host:lint`: runs `cargo gc clippy` with warnings denied: for the workspace without features, so that a normal build has no warning, for the workspace with all features, so that the code behind a feature is linted, and for each folder of `test-plugins`.
- `devenv tasks run host:test`: runs the full suite for the workspace with all features, so that the tests of the code behind a feature run. cargo-nextest runs each test in its own process and the test binaries side by side, then `cargo gc test --doc` runs the doc-tests, which nextest does not run (T-0086). The plugin host tests use `test-plugins/behavior`, `test-plugins/driver` and `test-plugins/scripted`, built for `wasm32-wasip2` into `target/test-plugins`, and the tests of the driver runtime use the scripted agent of `test-plugins/scripted-agent`, built for the host. Under nextest, a setup script in `.config/nextest.toml` builds them once before the tests start. Under `cargo test`, the first test that needs one builds it. Either way they need that target and a few minutes on the first run. `cargo gc test --package jade --test real_agent -- --ignored` sends prompts to the real Claude Code through the host, and needs it installed and signed in. Two of its tests list the models of Claude Code and Pi and start Pi on a model with no prompt, so they need Pi installed too.
- `devenv tasks run host:commit`: the checks to run before each commit (D-0106). It runs the checks of `host:format` and `host:lint`, then, through cargo-nextest, the tests of the crates that changed since its last passing run in this checkout and of the crates that depend on them (nextest's `rdeps()`), and the doc-tests. Every test runs when there is no record of a passing run, as in a new worktree, and when a change reaches outside `crates/`, other than Markdown files at the root and `.github`, or into a plugin crate, whose files other crates read. The record is the Git tree of the checkout, in `target/desktop-commit/passed`. Delete that folder to run every test again.
- `devenv tasks run host:plugins`: builds, for `wasm32-wasip2`, the components of the default plugins that `crates/jade/default-plugins.toml` lists. The build of `jade` embeds them in the binary and stops with a message that names this task when one is missing. `host:lint`, `host:test`, `host:commit` and `host:run` run it first. `--input profile=release` builds them for a release build of `jade`. To add a default plugin, add an entry to that file.
- `devenv tasks run host:schema`: writes the JSON Schema of the host protocol, generated from the types of `jade-protocol`, to `crates/jade-protocol/schema/host-protocol.schema.json`. A test of `jade-protocol` fails while the file differs from the types, so run it after changing a type and commit the file.
- `devenv tasks run host:run`: builds `jade-desktop` and `jade` into `target/debug`, then runs `jade-desktop`.

## Worktrees

- Each task runs in its own agent session and its own worktree.
- Create worktrees with the `worktree_create` tool or `/worktree create <name>`, never with `git worktree add`. It runs `git twig new -b <name> <path> HEAD` and prepares the worktree's devenv shell.
- Remove worktrees with the `worktree_remove` tool or `/worktree remove <path>`, never by hand. It removes a worktree only when nothing would be lost.
- git twig copies only committed files. Commit `devenv.nix` and `devenv.lock` before creating worktrees that depend on them.

## Validation

- Before each commit, run `devenv tasks run host:commit`. Before opening or updating a pull request, run the full suite once: `host:format`, `host:lint` and `host:test`, which includes the headless checks (D-0106). CI runs the full suite on every pull request and on `main`. Checks must pass without warnings.
- Do not commit or push unless the person asks. A subagent that carries out a task commits in its worktree, pushes its branch and opens a pull request without asking, and never merges it (D-0072).

## Commits

- Write commit messages as Conventional Commits: `<type>(<scope>): <summary>`, with a type such as `feat`, `fix`, `docs` or `chore`. Start the summary with a capital letter.
- When a commit carries out a record of the planning database (`Database/` in the Jade workspace), put the record's identifier in the scope: `feat(T-0012): Sign in with a passkey`, `chore(D-0005): Install the humanizer skill`. Use the task when there is one, and otherwise the decision, refinement or epic that the change carries out. Leave the scope out when no record applies.
