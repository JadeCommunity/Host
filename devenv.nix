{ config, pkgs, ... }:
let
  # The rune command lives in the state directory of each checkout, built from the revision of Cargo.toml.
  runeRoot = "${config.devenv.state}/rune-cli";
  # A Unix socket path holds at most 103 bytes on macOS, which a worktree path exceeds, so the socket of a live
  # window lives in /tmp under the name of the checkout.
  inspectSocket = "/tmp/jade-desktop-inspect-${baseNameOf (toString ./.)}.sock";
  # The headless checks of the main screens (T-0020), which desktop:headless and desktop:rune-bump run.
  headlessChecks = [ "cargo" "gc" "test" "--package" "jade-desktop" "--features" "playground" "--test" "headless" ];

  # The commands of desktop:format, desktop:lint and desktop:test, which desktop:commit runs too.
  # A bash task stops at the first command that fails, so each check is on its own line.
  formatChecks = ''
    cargo fmt --check
    cargo fmt --check --manifest-path test-plugins/behavior/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/driver/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/scripted/Cargo.toml
    cargo fmt --check --manifest-path test-plugins/scripted-agent/Cargo.toml
  '';
  # Without features, so that a normal build has no warning. With all of them, so that the code behind a feature is linted.
  # Each folder of test-plugins is its own workspace, so the first two commands skip them.
  lintChecks = ''
    cargo gc clippy --workspace --all-targets -- -D warnings
    cargo gc clippy --workspace --all-targets --all-features -- -D warnings
    cargo gc clippy --manifest-path test-plugins/behavior/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/driver/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/scripted/Cargo.toml --target wasm32-wasip2 -- -D warnings
    cargo gc clippy --manifest-path test-plugins/scripted-agent/Cargo.toml -- -D warnings
  '';
  # All features, so that the tests of the code behind a feature run. They include the tests that run without it.
  # nextest runs each test in its own process and the test binaries side by side (.config/nextest.toml). It does not run
  # doc-tests, so Cargo runs them after it. The library of jade-plugin-claude-code is only a cdylib, which cannot have
  # doc-tests, and Cargo warns about it in a --workspace run even with `doctest = false` (T-0089).
  nextestRun = [ "cargo" "gc" "nextest" "run" "--workspace" "--all-features" ];
  docTests = [ "cargo" "gc" "test" "--workspace" "--exclude" "jade-plugin-claude-code" "--all-features" "--doc" ];

  # The nsh command of Native Shell, from the archives of its release. Each archive holds the CLI and the runtime of its
  # own platform. nixpkgs has another program with this name. The nsh crates in interface/ keep the same version.
  nshVersion = "0.10.1";
  nshArchives = {
    aarch64-darwin.name = "nsh-macos-arm64";
    aarch64-darwin.hash = "sha256:cc5d47a2b914517ccf87d1077562daf8c4f1849ae2bd5a885290642f1aa50678";
    x86_64-darwin.name = "nsh-macos-x86_64";
    x86_64-darwin.hash = "sha256:c30785be36c32b79ab788fd0aa60a2b316a4bb188a43daf3311490b36f7835e3";
    aarch64-linux.name = "nsh-linux-arm64";
    aarch64-linux.hash = "sha256:5930aa77a4ad1d809f06dabf4dafd65f474e6ac0e751d51923c14e68a4e3acbf";
    x86_64-linux.name = "nsh-linux-x86_64";
    x86_64-linux.hash = "sha256:2db39dbf996459f477d34d7ab95e730ec4af1902965fd0b6cb9ea34bc1a18ed6";
  };
  nshArchive = nshArchives.${pkgs.stdenv.hostPlatform.system};
  nsh = pkgs.stdenvNoCC.mkDerivation {
    pname = "nsh";
    version = nshVersion;
    src = pkgs.fetchurl {
      url = "https://github.com/longbridge/nsh/releases/download/v${nshVersion}/${nshArchive.name}.tar.gz";
      hash = nshArchive.hash;
    };
    # The runtimes are signed ad hoc, and changing them breaks the signature.
    dontFixup = true;
    installPhase = ''
      mkdir -p $out
      cp -R . $out/
    '';
  };
in
{
  # The default plugins are WebAssembly components, and they build for this target (D-0032).
  languages.rust.targets = [ "wasm32-wasip2" ];

  # macOS draws the window's buttons and the rest of its chrome in the current style, Liquid Glass, only for an
  # application linked against the SDK of macOS 26 or later (D-0109). On macOS 27 the 26 and the 27 SDK drew the same
  # buttons as Finder's, and 27 is the version the owner runs (T-0094). The minimum macOS stays the 14.0 of nixpkgs.
  apple.sdk = pkgs.lib.mkIf pkgs.stdenv.hostPlatform.isDarwin pkgs.apple-sdk_27;

  # desktop:test and desktop:commit run the tests through cargo-nextest (T-0086).
  packages = with pkgs; [ cargo-nextest nsh ];

  # toString keeps the path of this checkout, so the tasks also run when the Jade workspace imports this file.
  tasks."desktop:format".exec = formatChecks;
  tasks."desktop:format".cwd = toString ./.;

  tasks."desktop:lint".exec = lintChecks;
  tasks."desktop:lint".cwd = toString ./.;
  # Clippy runs the build script of jade, which embeds the components (D-0084).
  tasks."desktop:lint".after = [ "desktop:plugins" ];

  tasks."desktop:test".exec = ''
    ${pkgs.lib.escapeShellArgs nextestRun}
    ${pkgs.lib.escapeShellArgs docTests}
  '';
  tasks."desktop:test".cwd = toString ./.;
  tasks."desktop:test".after = [ "desktop:plugins" ];

  # The checks an agent runs before each commit (D-0106): those of desktop:format and desktop:lint, then the tests of the
  # crates that changed since the last run that passed in this checkout, and of the crates that depend on them, which
  # nextest's rdeps() selects. With no record of a passing run, as in a new worktree, every test runs. The record is the
  # Git tree of the checkout, tracked and untracked files alike, in target/desktop-commit.
  tasks."desktop:commit".package = pkgs.bun;
  tasks."desktop:commit".cwd = toString ./.;
  tasks."desktop:commit".after = [ "desktop:plugins" ];
  tasks."desktop:commit".exec = ''
    import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
    import { basename, dirname, relative } from "node:path";

    const record = process.cwd() + "/target/desktop-commit";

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
        // can a plugin: jade embeds the components, and the tests of other crates read its icons and recordings, which
        // Cargo's graph does not show.
        const name = folders.get(file.match(/^crates\/[^/]+/)?.[0] ?? "");
        if (name === undefined || name.startsWith("jade-plugin-")) return "all";

        changed.add(name);
      }

      return [...changed];
    }

    const tree = currentTree();
    const packages = changedPackages(tree);

    run(["bash", "-e", "-c", ${builtins.toJSON (formatChecks + lintChecks)}]);

    if (packages === "all") {
      console.error("desktop:commit: running every test");
      run(${builtins.toJSON nextestRun});
      run(${builtins.toJSON docTests});
    } else if (packages.length > 0) {
      console.error("desktop:commit: running the tests of " + packages.join(", ") + " and of the crates that depend on them");
      run([...${builtins.toJSON nextestRun}, "--no-tests=warn", "--filterset", packages.map((name) => "rdeps(=" + name + ")").join(" | ")]);
      run(${builtins.toJSON docTests});
    } else {
      console.error("desktop:commit: no crate changed since the last passing run, so no test runs");
    }

    if (tree !== undefined) writeFileSync(record + "/passed", tree + "\n");
  '';

  # Compares the shell, the session view, a permission request, the session view with the sidebar hidden, the settings
  # window, and a new session with its list of models and with its effort at the top level with the snapshots in
  # crates/jade-desktop/tests/snapshots, without a display or a GPU (T-0020). desktop:test runs the same checks.
  # --input accept=true writes the new rendering over the snapshots of each screen that changed.
  tasks."desktop:headless".package = pkgs.bun;
  tasks."desktop:headless".cwd = toString ./.;
  tasks."desktop:headless".exec = ''
    const { accept } = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");
    const environment = String(accept) === "true" ? { ...process.env, JADE_ACCEPT_SNAPSHOTS: "1" } : process.env;

    const result = Bun.spawnSync(${builtins.toJSON headlessChecks}, { env: environment, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';

  # Writes the JSON Schema of the host protocol, generated from the types of jade-protocol (D-0071).
  # A test of jade-protocol fails while the file in the repository differs from the types.
  tasks."desktop:schema".exec = "cargo gc run --quiet --package jade-protocol --example schema";
  tasks."desktop:schema".cwd = toString ./.;

  # Builds the components of the default plugins, which crates/jade/default-plugins.toml lists. The build of jade
  # embeds them (D-0084), and stops with a message that names this task when one is missing.
  # --input profile=release builds them for a release build of jade.
  # The build strips the debug information and remaps the paths of this machine, because the components end up in the binary.
  tasks."desktop:plugins".package = pkgs.bun;
  tasks."desktop:plugins".cwd = toString ./.;
  tasks."desktop:plugins".exec = ''
    const defaults = Bun.TOML.parse(await Bun.file("crates/jade/default-plugins.toml").text()) as { plugin: { package: string }[] };

    const { profile } = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");
    const packages = defaults.plugin.flatMap((entry) => ["--package", entry.package]);
    const options = profile === "release" ? ["--release"] : [];

    const sysroot = Bun.spawnSync(["rustc", "--print", "sysroot"]).stdout.toString().trim();
    const cargoHome = process.env.CARGO_HOME ?? process.env.HOME + "/.cargo";
    const flags = [
      process.env.RUSTFLAGS ?? "",
      "-C strip=debuginfo",
      "--remap-path-prefix=" + process.cwd() + "=/desktop",
      "--remap-path-prefix=" + cargoHome + "=/cargo",
      "--remap-path-prefix=" + sysroot + "=/sysroot",
    ].join(" ");

    const command = ["cargo", "gc", "build", "--target", "wasm32-wasip2", ...options, ...packages];
    const result = Bun.spawnSync(command, { env: { ...process.env, RUSTFLAGS: flags }, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';

  # Both binaries land in target/debug, the directory where jade-desktop looks for jade (T-0017).
  # --input inspect=true makes the window listen on the inspect socket that the rune MCP server uses, so an agent can
  # take screenshots, read the tree and drive it through the MCP tools (T-0054). Without it the window has no socket,
  # because while one is on Rune shows no file dialog and keeps it for rune inspect to answer (T-0073).
  tasks."desktop:run".package = pkgs.bun;
  tasks."desktop:run".cwd = toString ./.;
  tasks."desktop:run".exec = ''
    import { rmSync } from "node:fs";

    const { inspect } = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");

    const build = Bun.spawnSync(["cargo", "gc", "build", "-p", "jade", "-p", "jade-desktop"], { stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    if (build.exitCode !== 0) process.exit(build.exitCode ?? 1);

    const { RUNE_INSPECT_SOCKET: _, ...environment } = process.env;
    const socket = "${inspectSocket}";
    if (String(inspect) === "true") {
      rmSync(socket, { force: true });
      environment.RUNE_INSPECT_SOCKET = socket;
    }

    const result = Bun.spawnSync(["target/debug/jade-desktop"], { env: environment, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';
  tasks."desktop:run".after = [ "desktop:plugins" ];

  # Moves the Rune pin to a revision of its dev branch, then builds and runs the headless checks.
  # The revision is a task input: devenv tasks run desktop:rune-bump --input revision=<commit>.
  # Without it, the task uses the head of dev.
  tasks."desktop:rune-bump".package = pkgs.bun;
  tasks."desktop:rune-bump".cwd = toString ./.;
  tasks."desktop:rune-bump".after = [ "desktop:plugins" ];
  tasks."desktop:rune-bump".exec = ''
    const repositoryUrl = "https://github.com/anomalyco/rune";

    function fail(message: string): never {
      console.error("rune-bump: " + message);
      process.exit(1);
    }

    function run(command: string[], failure: string): void {
      const result = Bun.spawnSync(command, { stdin: "inherit", stdout: "inherit", stderr: "inherit" });
      if (result.exitCode !== 0) fail(failure);
    }

    // Compares dotted version numbers, so that 1.9 is older than 1.10.
    function isOlder(left: string, right: string): boolean {
      const leftParts = left.split(".").map(Number);
      const rightParts = right.split(".").map(Number);
      for (let index = 0; index < Math.max(leftParts.length, rightParts.length); index++) {
        const difference = (leftParts[index] ?? 0) - (rightParts[index] ?? 0);
        if (difference !== 0) return difference < 0;
      }
      return false;
    }

    const input = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");
    let revision: string = input.revision === undefined ? "" : String(input.revision);

    if (revision === "") {
      const result = Bun.spawnSync(["git", "ls-remote", repositoryUrl, "refs/heads/dev"]);
      revision = result.stdout.toString().split("\t")[0].trim();
      if (result.exitCode !== 0 || revision === "") fail("could not read the head of the dev branch");
      console.log("rune-bump: no revision input, using the head of dev: " + revision);
    }

    // The raw file URL and the Cargo pin both need the full commit hash.
    if (!/^[0-9a-f]{40}$/.test(revision)) {
      fail("the revision input must be a full 40-character commit hash, got '" + revision + "'");
    }

    const toolchainResponse = await fetch(repositoryUrl.replace("github.com", "raw.githubusercontent.com") + "/" + revision + "/rust-toolchain.toml");
    if (!toolchainResponse.ok) fail("could not read rust-toolchain.toml at revision " + revision);

    const required = (await toolchainResponse.text()).match(/^channel\s*=\s*"([0-9][0-9.]*)"/m)?.[1];
    if (required === undefined) fail("revision " + revision + " does not pin a numbered Rust version");

    const available = Bun.spawnSync(["rustc", "--version"]).stdout.toString().split(" ")[1];
    if (isOlder(available, required)) {
      fail("revision " + revision + " needs Rust " + required + ", and the toolchain is " + available + ". Nothing was changed.");
    }

    // Both dependencies carry the same revision, on their own line.
    const manifest = Bun.file("Cargo.toml");
    let replacements = 0;
    const updated = (await manifest.text()).replace(/^(rune(?:-kit)? = \{ git = .*?rev = ")[0-9a-f]+(")/gm, (_match, before, after) => {
      replacements++;
      return before + revision + after;
    });
    if (replacements !== 2) fail("could not set the revision in Cargo.toml");
    await Bun.write(manifest, updated);

    run(["cargo", "update", "--package", "rune", "--package", "rune-kit"], "cargo update failed");
    run(["cargo", "gc", "build", "--workspace"], "build failed at revision " + revision);

    run(${builtins.toJSON headlessChecks}, "headless checks failed at revision " + revision + ". The failures name the screens that changed.");

    console.log("rune-bump: Rune is pinned at " + revision + " (Rust " + required + ")");
  '';

  # Opens Rune's Playground on the stories of the theme: the tokens and the main rune-kit components (T-0031).
  # The stories are behind the playground feature of jade-desktop, which this task turns on.
  # Each task input becomes an option of the program. --input playground="Controls/Switch" opens that story,
  # and --input snap=target/switch.png --input size=800x400 renders it to a PNG without a window.
  # Without the playground input, the Playground opens on its list of stories.
  tasks."desktop:playground".package = pkgs.bun;
  tasks."desktop:playground".cwd = toString ./.;
  tasks."desktop:playground".exec = ''
    import { rmSync } from "node:fs";

    const { playground, ...rest } = JSON.parse(process.env.DEVENV_TASK_INPUT ?? "{}");
    const { snap } = rest;
    const options = Object.entries(rest).flatMap(([name, value]) => ["--" + name, String(value)]);
    const story = playground === undefined ? [] : [String(playground)];

    const command = ["cargo", "gc", "run", "-p", "jade-desktop", "--features", "playground", "--bin", "jade-playground", "--", ...options, "--playground", ...story];

    // A window listens on the socket of the rune MCP server. The headless render with snap has no window to inspect.
    const socket = "${inspectSocket}";
    const environment = snap === undefined ? { ...process.env, RUNE_INSPECT_SOCKET: socket } : process.env;
    if (snap === undefined) rmSync(socket, { force: true });

    const result = Bun.spawnSync(command, { env: environment, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
    process.exit(result.exitCode ?? 1);
  '';

  # Builds rune, Rune's command line, from the revision that Cargo.toml pins, so that it and the application speak the
  # same inspect protocol (T-0054). The task is done when rune --version names that revision, so a bump of the pin
  # builds it again. It is not part of the shell start, because the build takes about 45 seconds. Run it once in a
  # checkout with devenv tasks run desktop:rune-cli.
  # It needs the pin on one line, as desktop:rune-bump keeps it.
  tasks."desktop:rune-cli".cwd = toString ./.;
  tasks."desktop:rune-cli".status = ''
    revision=$(sed -n 's/^rune = .*rev = "\([0-9a-f]*\)".*/\1/p' Cargo.toml)
    test -x "${runeRoot}/bin/rune" && "${runeRoot}/bin/rune" --version | grep -q "($(printf %.12s "$revision"))"
  '';
  tasks."desktop:rune-cli".exec = ''
    revision=$(sed -n 's/^rune = .*rev = "\([0-9a-f]*\)".*/\1/p' Cargo.toml)
    cargo install --git https://github.com/anomalyco/rune --rev "$revision" rune-cli --locked --force --root "${runeRoot}"
  '';

  # The unslop design skill (CC-BY-4.0). Like the skills of the Nix profile, it is fetched when a shell starts, only when
  # it is missing and never in CI (T-0090), and skills-lock.json pins it.
  tasks."skills:unslop".exec = "bunx skills add https://github.com/heydamir/unslop --skill unslop -a pi";
  tasks."skills:unslop".status = ''test -n "''${CI:-}" || test -d .agents/skills/unslop'';
  tasks."skills:unslop".before = [ "devenv:enterShell" ];

  enterShell = ''
    export PATH="${runeRoot}/bin:$PATH"
  '';

  # The Pi MCP server of rune inspect. Its tools read and drive a window that runs with RUNE_INSPECT_SOCKET set to
  # the socket above, which desktop:run --input inspect=true and desktop:playground set for the window they start.
  pi.mcpServers.rune.command = "${runeRoot}/bin/rune";
  pi.mcpServers.rune.args = [ "inspect" "--socket" inspectSocket "mcp" ];

  # Writes the icons that Jade draws from the pinned packages of Iconify JSON (D-0090). The list, the pinned versions and
  # the agents' marks are in crates/jade-desktop/icons.toml. The task writes src/icons/generated.rs, with one static Icon
  # of Rune for each listed icon, and the icon.svg of each agent. It reads the network only for a package that
  # target/icon-sets does not hold yet, and no build reads the network or npm. A test of jade-desktop fails while the
  # generated files are out of step with the list.
  tasks."desktop:icons".package = pkgs.bun;
  tasks."desktop:icons".cwd = toString ./.;
  tasks."desktop:icons".exec = ''
    import { mkdir } from "node:fs/promises";

    type IconData = { body?: string; width?: number; height?: number; left?: number; top?: number; rotate?: number; hFlip?: boolean; vFlip?: boolean };
    type Alias = IconData & { parent: string };
    type SetData = { icons: Record<string, IconData>; aliases?: Record<string, Alias>; width?: number; height?: number };
    type SetInformation = { name: string; version: string; license: { spdx: string; url: string } };
    type Agent = { name: string; icon: string; document: string; color: string };
    type Resolved = { body: string; left: number; top: number; width: number; height: number };

    const listPath = "crates/jade-desktop/icons.toml";
    const modulePath = "crates/jade-desktop/src/icons/generated.rs";

    function fail(message: string): never {
      console.error("icons: " + message);
      process.exit(1);
    }

    // Reads the files of an npm tarball, once it is gunzipped.
    function readTarball(archive: Uint8Array): Map<string, Uint8Array> {
      const decoder = new TextDecoder();
      const files = new Map<string, Uint8Array>();
      let offset = 0;

      while (offset + 512 <= archive.length) {
        const header = archive.subarray(offset, offset + 512);
        const name = decoder.decode(header.subarray(0, 100)).replace(/\0.*$/s, "");
        if (name === "") break;

        const size = parseInt(decoder.decode(header.subarray(124, 136)).replace(/\0.*$/s, "").trim(), 8);
        const kind = String.fromCharCode(header[156]);
        offset += 512;

        if (kind === "0" || kind === "\0") files.set(name, archive.subarray(offset, offset + size));
        offset += Math.ceil(size / 512) * 512;
      }

      return files;
    }

    async function packageArchive(prefix: string, version: string): Promise<Uint8Array> {
      const cache = "target/icon-sets/" + prefix + "-" + version + ".tgz";
      if (await Bun.file(cache).exists()) return new Uint8Array(await Bun.file(cache).arrayBuffer());

      const metadataResponse = await fetch("https://registry.npmjs.org/@iconify-json/" + prefix + "/" + version);
      if (!metadataResponse.ok) fail("npm has no @iconify-json/" + prefix + " " + version);

      const { dist } = (await metadataResponse.json()) as { dist: { tarball: string; integrity: string } };
      const archiveResponse = await fetch(dist.tarball);
      if (!archiveResponse.ok) fail("could not download " + dist.tarball);

      const archive = new Uint8Array(await archiveResponse.arrayBuffer());
      const integrity = "sha512-" + new Bun.CryptoHasher("sha512").update(archive).digest("base64");
      if (integrity !== dist.integrity) fail("the download of @iconify-json/" + prefix + " " + version + " does not match its integrity");

      await mkdir("target/icon-sets", { recursive: true });
      await Bun.write(cache, archive);

      return archive;
    }

    async function loadSet(prefix: string, version: string): Promise<{ data: SetData; information: SetInformation }> {
      const files = readTarball(Bun.gunzipSync(await packageArchive(prefix, version)));
      const read = (name: string) => {
        const content = files.get("package/" + name);
        if (content === undefined) fail("@iconify-json/" + prefix + " " + version + " has no " + name);
        return JSON.parse(new TextDecoder().decode(content));
      };

      const published = read("package.json");
      if (published.version !== version) fail("@iconify-json/" + prefix + " is at " + published.version + ", not " + version);

      return { data: read("icons.json"), information: read("info.json") };
    }

    // Follows an alias to its icon, and adds the transformations along the way, as Iconify does.
    function resolve(data: SetData, name: string): IconData | undefined {
      const icon = data.icons[name];
      if (icon !== undefined) return icon;

      const alias = data.aliases?.[name];
      if (alias === undefined) return undefined;

      const parent = resolve(data, alias.parent);
      if (parent === undefined) return undefined;

      return {
        ...parent,
        ...alias,
        rotate: ((parent.rotate ?? 0) + (alias.rotate ?? 0)) % 4,
        hFlip: (parent.hFlip ?? false) !== (alias.hFlip ?? false),
        vFlip: (parent.vFlip ?? false) !== (alias.vFlip ?? false),
      };
    }

    // The body of an icon with its flip and rotation applied, and the box that it draws in.
    function place(data: SetData, icon: IconData): Resolved {
      const box = { left: icon.left ?? 0, top: icon.top ?? 0, width: icon.width ?? data.width ?? 16, height: icon.height ?? data.height ?? 16 };
      const transformations: string[] = [];

      if (icon.hFlip) {
        transformations.push("translate(" + (box.width + box.left) + " " + (0 - box.top) + ")", "scale(-1 1)");
        box.left = 0;
        box.top = 0;
      }
      if (icon.vFlip) {
        transformations.push("translate(" + (0 - box.left) + " " + (box.height + box.top) + ")", "scale(1 -1)");
        box.left = 0;
        box.top = 0;
      }

      const quarterTurns = (icon.rotate ?? 0) % 4;
      if (quarterTurns === 1) {
        const center = box.height / 2 + box.top;
        transformations.push("rotate(90 " + center + " " + center + ")");
      } else if (quarterTurns === 2) {
        transformations.push("rotate(180 " + (box.width / 2 + box.left) + " " + (box.height / 2 + box.top) + ")");
      } else if (quarterTurns === 3) {
        const center = box.width / 2 + box.left;
        transformations.push("rotate(-90 " + center + " " + center + ")");
      }
      if (quarterTurns % 2 === 1) {
        [box.left, box.top] = [box.top, box.left];
        [box.width, box.height] = [box.height, box.width];
      }

      const body = icon.body ?? "";
      return { ...box, body: transformations.length === 0 ? body : '<g transform="' + transformations.join(" ") + '">' + body + "</g>" };
    }

    // A Rust string literal that holds the text as it is.
    function rustString(text: string): string {
      if (!text.includes('"') && !text.includes("\\")) return '"' + text + '"';

      let hashes = "#";
      while (text.includes('"' + hashes)) hashes += "#";

      return "r" + hashes + '"' + text + '"' + hashes;
    }

    function rustFloat(value: number): string {
      return Number.isInteger(value) ? value + ".0" : String(value);
    }

    function rustIdentifier(prefix: string, name: string): string {
      return (prefix + "_" + name).toUpperCase().replace(/[^A-Z0-9]/g, "_");
    }

    const list = Bun.TOML.parse(await Bun.file(listPath).text()) as { icons: string[]; sets: Record<string, { version: string }>; agents: Agent[] };

    const sets = new Map<string, { data: SetData; information: SetInformation; version: string }>();
    for (const [prefix, { version }] of Object.entries(list.sets)) {
      sets.set(prefix, { ...(await loadSet(prefix, version)), version });
    }

    const statics: string[] = [];
    const identifiers = new Set<string>();
    const resolved = new Map<string, Resolved>();

    for (const reference of list.icons) {
      const [prefix, name, ...rest] = reference.split(":");
      if (prefix === undefined || name === undefined || rest.length > 0) fail("'" + reference + "' is not written as set:name");

      const set = sets.get(prefix);
      if (set === undefined) fail("'" + reference + "' is from a set that [sets] does not pin");

      const icon = resolve(set.data, name);
      if (icon === undefined) fail("'" + reference + "' is not in @iconify-json/" + prefix + " " + set.version);

      const identifier = rustIdentifier(prefix, name);
      if (identifiers.has(identifier)) fail("'" + reference + "' is listed twice, or clashes with another name");
      identifiers.add(identifier);

      const placed = place(set.data, icon);
      resolved.set(reference, placed);

      const square = placed.left === 0 && placed.top === 0 && placed.width === placed.height;
      const view = square ? rustFloat(placed.width) : "0.0";
      const body = square
        ? placed.body
        : '<svg xmlns="http://www.w3.org/2000/svg" viewBox="' + [placed.left, placed.top, placed.width, placed.height].join(" ") + '">' + placed.body + "</svg>";

      statics.push(
        "pub static " + identifier + ": Icon = Icon {\n\tname: " + rustString(reference) + ",\n\tview: " + view + ",\n\tbody: " + rustString(body) + ",\n};\n",
      );
    }

    const all = "pub static ALL: &[&Icon] = &[\n" + [...identifiers].map((identifier) => "\t&" + identifier + ",\n").join("") + "];\n";
    const content = "use rune::Icon;\n\n" + statics.join("\n") + "\n" + all;
    const digest = new Bun.CryptoHasher("sha256").update(content).digest("hex");

    const header =
      [
        "//! Generated by `devenv tasks run desktop:icons` from `crates/jade-desktop/icons.toml`. Do not edit it by hand.",
        "//!",
        ...[...sets].map(([prefix, set]) => {
          const { name, version, license } = set.information;
          return "//! - `" + prefix + "`: " + name + " " + version + ", from `@iconify-json/" + prefix + "` " + set.version + ", license " + license.spdx + " (<" + license.url + ">).";
        }),
        "//!",
        "//! Digest of the icons: sha256:" + digest,
      ].join("\n") + "\n\n";

    await Bun.write(modulePath, header + content);

    for (const agent of list.agents) {
      const placed = resolved.get(agent.icon);
      if (placed === undefined) fail("the agent " + agent.name + " draws " + agent.icon + ", which `icons` does not list");

      const [prefix] = agent.icon.split(":");
      const set = sets.get(prefix);
      if (set === undefined || placed.left !== 0 || placed.top !== 0) fail(agent.icon + " cannot be written as an SVG document");

      const body = placed.body.replaceAll('fill="currentColor"', 'fill="' + agent.color + '"');
      const document =
        "<!--\n" +
        "\tSource: " + agent.icon + " of " + set.information.name + " " + set.information.version + " (@iconify-json/" + prefix + " " + set.version + ").\n" +
        "\t" + set.information.name + " licenses the drawing under " + set.information.license.spdx + ". The " + agent.name + " mark stays a trademark of its owner.\n" +
        "\tGenerated by `devenv tasks run desktop:icons`. Do not edit it by hand.\n" +
        "-->\n" +
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ' + placed.width + " " + placed.height + '" width="' + placed.width + '" height="' + placed.height + '">\n' +
        "\t" + body + "\n" +
        "</svg>\n";

      await Bun.write(agent.document, document);
    }

    console.log("icons: wrote " + list.icons.length + " icons and " + list.agents.length + " marks");
  '';
}
