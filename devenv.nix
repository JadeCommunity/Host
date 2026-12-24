{ config, lib, pkgs, ... }:
let
  # The commands of host:format, host:lint and host:test, which host:commit runs too.
  # A bash task stops at the first command that fails, so each check is on its own line.
  formatChecks = ''
    cargo fmt --check
    cargo fmt --check --manifest-path test-plugins/behavior/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/driver/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/scripted/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/scripted-agent/Cargo.toml
  '';
  # Without features, so that a normal build has no warning. With all of them, so that the code behind a feature is linted.
  # jade-runner has its code only when it is built as a component.
  # Each folder of test-plugins is its own workspace, so the first two commands skip them.
  lintChecks = ''
    cargo gc clippy --workspace --all-targets -- -D warnings
    cargo gc clippy --workspace --all-targets --all-features -- -D warnings
    cargo gc clippy --package jade-runner --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/behavior/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/driver/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/scripted/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/scripted-agent/Cargo.toml -- -D warnings
  '';
  # All features, so that the tests of the code behind a feature run. They include the tests that run without it.
  # nextest runs each test in its own process and the test binaries side by side (.config/nextest.toml). It does not run
  # doc-tests, so Cargo runs them after it. The libraries of jade-plugin-claude-code and of jade-runner are only a cdylib,
  # which cannot have doc-tests, and Cargo warns about it in a --workspace run even with `doctest = false` (T-0089).
  nextestRun = [ "cargo" "gc" "nextest" "run" "--workspace" "--all-features" ];
  docTests = [ "cargo" "gc" "test" "--workspace" "--exclude" "jade-plugin-claude-code" "--exclude" "jade-runner" "--all-features" "--doc" ];
  # A C compiler for wasm32-wasip2, in the layout of the WASI SDK, which is where rquickjs-sys looks for one. It only
  # compiles QuickJS: Rust links it, with the libc of its own target, so the sysroot needs the headers alone. nixpkgs
  # has them for wasip1. QuickJS uses the part of libc that both have, and clang looks in the folder of its target.
  wasiCompiler = pkgs.runCommand "wasi-compiler" { } ''
    mkdir -p $out/bin $out/share/wasi-sysroot/include
    ln -s ${lib.getExe' pkgs.llvmPackages.clang-unwrapped "clang"} $out/bin/clang
    ln -s ${lib.getExe' pkgs.llvmPackages.llvm "llvm-ar"} $out/bin/ar
    ln -s ${pkgs.pkgsCross.wasi32.wasilibc.dev}/include/wasm32-wasip1 $out/share/wasi-sysroot/include/wasm32-wasip2
  '';
in
{
  # The skill of this repository, only in its checkouts: the Jade workspace imports this file too.
  pi.skills = lib.mkIf (config.devenv.root == toString ./.) {
    host-tasks = ./skills/host-tasks;
  };

  # The default plugins are WebAssembly components, and they build for this target (D-0032).
  languages.rust.targets = [ "wasm32-wasip2" ];

  # Without it, the build script of rquickjs-sys downloads the WASI SDK, about 110 MB, for each target directory (T-0098).
  env.WASI_SDK = "${wasiCompiler}";

  # macOS draws the window's buttons and the rest of its chrome in the current style, Liquid Glass, only for an
  # application linked against the SDK of macOS 26 or later (D-0109). On macOS 27 the 26 and the 27 SDK drew the same
  # buttons as Finder's, and 27 is the version the owner runs (T-0094). The minimum macOS stays the 14.0 of nixpkgs.
  apple.sdk = pkgs.lib.mkIf pkgs.stdenv.hostPlatform.isDarwin pkgs.apple-sdk_27;

  # host:test and host:commit run the tests through cargo-nextest (T-0086).
  packages = with pkgs; [ cargo-nextest ];

  # toString keeps the path of this checkout, so the tasks also run when the Jade workspace imports this file.
  tasks."host:format".exec = formatChecks;
  tasks."host:format".cwd = toString ./.;

  tasks."host:lint".exec = lintChecks;
  tasks."host:lint".cwd = toString ./.;
  # Clippy runs the build script of jade, which embeds the components (D-0084).
  tasks."host:lint".after = [ "host:plugins" ];

  tasks."host:test".exec = ''
    ${pkgs.lib.escapeShellArgs nextestRun}
    ${pkgs.lib.escapeShellArgs docTests}
  '';
  tasks."host:test".cwd = toString ./.;
  tasks."host:test".after = [ "host:plugins" ];

  # The checks an agent runs before each commit (D-0106): those of host:format and host:lint, then the tests of the
  # crates that changed since the last run that passed in this checkout, and of the crates that depend on them, which
  # nextest's rdeps() selects. With no record of a passing run, as in a new worktree, every test runs. The record is the
  # Git tree of the checkout, tracked and untracked files alike, in target/host-commit.
  tasks."host:commit".package = pkgs.bun;
  tasks."host:commit".cwd = toString ./.;
  tasks."host:commit".after = [ "host:plugins" ];
  tasks."host:commit".exec = ''
    import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
    import { basename, dirname, relative } from "node:path";

    const record = process.cwd() + "/target/host-commit";

    function run(command: string[]): void {
      const result = Bun.spawnSync(command, { stdin: "inherit", stdout: "inherit", stderr: "inherit" });
      if (result.exitCode !== 0) process.exit(result.exitCode ?? 1);
    }

    function read(command: string[], environment: Record<string, string | undefined> = process.env): string | undefined {
      const result = Bun.spawnSync(command, { env: environment, stdout: "pipe", stderr: "pipe" });
      return result.exitCode === 0 ? result.stdout.toString().trim() : undefined;
    }

    // The tree of the checkout as it is now, written through a copy of the index so that the real one does not change.
    // Undefined outside a Git repository.
    function currentTree(): string | undefined {
      const index = read(["git", "rev-parse", "--path-format=absolute", "--git-path", "index"]);
      if (index === undefined) return undefined;

      mkdirSync(record, { recursive: true });
      const copy = record + "/index";
      if (existsSync(index)) copyFileSync(index, copy);

      const environment = { ...process.env, GIT_INDEX_FILE: copy };
      if (read(["git", "add", "--all"], environment) === undefined) return undefined;

      return read(["git", "write-tree"], environment);
    }

    // The packages that changed since the last passing run, or "all" when that is unknown or a change reaches outside
    // the crates.
    function changedPackages(tree: string | undefined): string[] | "all" {
      const passed = existsSync(record + "/passed") ? readFileSync(record + "/passed", "utf8").trim() : undefined;
      if (tree === undefined || passed === undefined) return "all";

      const difference = read(["git", "diff", "--name-only", "--no-renames", passed, tree]);
      if (difference === undefined) return "all";

      const metadata = JSON.parse(read(["cargo", "metadata", "--no-deps", "--format-version", "1"]) ?? "{}");
      const packages: { name: string; manifest_path: string }[] = metadata.packages ?? [];
      const folders = new Map(packages.map((entry) => [relative(process.cwd(), dirname(entry.manifest_path)), entry.name]));

      const changed = new Set<string>();
      for (const file of difference.split("\n").filter((line) => line !== "")) {
        // Documentation, CI and Finder's files do not change what a test sees.
        if (basename(file) === ".DS_Store" || /^[^/]+\.md$/.test(file) || file.startsWith(".github/")) continue;

        // Anything else outside a crate, such as Cargo.lock, wit, test-plugins or devenv.nix, can change every test. So
        // can a plugin and the runner: jade embeds the components, and the tests of other crates run them and read their
        // icons and recordings, which Cargo's graph does not show.
        const name = folders.get(file.match(/^crates\/[^/]+/)?.[0] ?? "");
        if (name === undefined || name === "jade-runner" || name.startsWith("jade-plugin-")) return "all";

        changed.add(name);
      }

      return [...changed];
    }

    const tree = currentTree();
    const packages = changedPackages(tree);

    run(["bash", "-e", "-c", ${builtins.toJSON (formatChecks + lintChecks)}]);

    if (packages === "all") {
      console.error("host:commit: running every test");
      run(${builtins.toJSON nextestRun});
      run(${builtins.toJSON docTests});
    } else if (packages.length > 0) {
      console.error("host:commit: running the tests of " + packages.join(", ") + " and of the crates that depend on them");
      run([...${builtins.toJSON nextestRun}, "--no-tests=warn", "--filterset", packages.map((name) => "rdeps(=" + name + ")").join(" | ")]);
      run(${builtins.toJSON docTests});
    } else {
      console.error("host:commit: no crate changed since the last passing run, so no test runs");
    }

    if (tree !== undefined) writeFileSync(record + "/passed", tree + "\n");
  '';

  # Writes the JSON Schema of the host protocol, generated from the types of jade-protocol (D-0071).
  # A test of jade-protocol fails while the file in the repository differs from the types.
  tasks."host:schema".exec = "cargo gc run --quiet --package jade-protocol --example schema";
  tasks."host:schema".cwd = toString ./.;

  # Builds the components of the default plugins, which crates/jade/default-plugins.toml lists, and the runner of the
  # plugins in JavaScript. The build of jade embeds them (D-0084, D-0112), and stops with a message that names this task
  # when one is missing.
  # --input profile=release builds them for a release build of jade.
  # The build strips the debug information and remaps the paths of this machine, because the components end up in the binary.
  tasks."host:plugins".package = pkgs.bun;
  tasks."host:plugins".cwd = toString ./.;
  tasks."host:plugins".exec = ''
    const defaults = Bun.TOML.parse(await Bun.file("crates/jade/default-plugins.toml").text()) as { plugin: { package: string }[] };

    const { profile } = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");
    const packages = [...defaults.plugin.map((entry) => entry.package), "jade-runner"].flatMap((name) => ["--package", name]);
    const options = profile === "release" ? ["--release"] : [];

    const sysroot = Bun.spawnSync(["rustc", "--print", "sysroot"]).stdout.toString().trim();
    const cargoHome = process.env.CARGO_HOME ?? process.env.HOME + "/.cargo";
    const flags = [
      process.env.RUSTFLAGS ?? "",
      "-C strip=debuginfo",
      "--remap-path-prefix=" + process.cwd() + "=/host",
      "--remap-path-prefix=" + cargoHome + "=/cargo",
      "--remap-path-prefix=" + sysroot + "=/sysroot",
    ].join(" ");

    const command = ["cargo", "gc", "build", "--target", "wasm32-wasip2", ...options, ...packages];
    const result = Bun.spawnSync(command, { env: { ...process.env, RUSTFLAGS: flags }, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';

  # Both binaries land in target/debug, the directory where jade-desktop looks for jade (T-0017).
  tasks."host:run".package = pkgs.bun;
  tasks."host:run".cwd = toString ./.;
  tasks."host:run".exec = ''
    const build = Bun.spawnSync(["cargo", "gc", "build", "-p", "jade", "-p", "jade-desktop"], { stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    if (build.exitCode !== 0) process.exit(build.exitCode ?? 1);

    const result = Bun.spawnSync(["target/debug/jade-desktop"], { stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';
  tasks."host:run".after = [ "host:plugins" ];
}
