# Host

The Jade host and its command line, written in Rust. It is one of the repositories of the Jade workspace, and it was named Desktop until D-0110.

`crates/jade-desktop` is the earlier desktop application, on Rune. The Application repository replaces it (D-0111). Until that is done it still builds and its tests run, and it gets no new features. Its texts name devenv tasks that are gone, such as `desktop:icons` and `desktop:headless`.

- Write code, comments, commit messages, file names and documentation in English.
- Never abbreviate a word in a name the project defines: `configuration`, not `conf`.
- Run Cargo through cargo gc (`cargo gc build`), and never `cargo clean`. Write no `unsafe` code.
- Create and remove worktrees only with the `worktree_create` and `worktree_remove` tools.
- Do not commit or push unless the person asks. A subagent that carries out a task commits, pushes its branch and opens a pull request, and never merges (D-0072).
- Record the work in the planning database: a task for each piece of work, a decision for each choice of the owner.
- Before each commit, run `devenv tasks run host:commit`. Before a pull request, run `host:format`, `host:lint` and `host:test`. Checks pass without warnings.

## Skills

Load a skill before the work it covers:

| Skill | Work |
| --- | --- |
| `host-tasks` | running, changing or adding a task, a check or a test |
| `jade-rust` | writing or reviewing Rust or a `Cargo.toml` |
| `jade-code` | writing or reviewing code |
| `jade-tooling` | devenv files, tasks, tools and skills |
| `jade-workflow` | a worktree, a commit, a push or a pull request |
| `jade-planning` | a record of the planning database |
| `humanizer` | Markdown, a commit body or the text of a pull request |
