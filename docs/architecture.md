# Architecture

manax has two halves that share one data model:

- **The Nix side** (`nix/`) reads the TOML files at evaluation time and turns them into
  packages, NixOS options and the app profile. It never writes anything.
- **The CLI** (`src/`, Rust) edits the TOML files, runs nix to build and activate, and
  commits. It never evaluates the TOML semantics differently from the Nix side. Both
  implement the same rule: installed = profile on and not removed, or extra.

```
                        nixos-config (git)
          ┌───────────────────────────────────────────────┐
 mx ───▶  │ packages/catalog.toml   hosts/<h>/packages.toml│ ──▶ git commit "manax: ..."
  edits   │ flake.nix (inputs)      packages/custom/*.nix  │
          └───────────────────────────────────────────────┘
                 │ fromTOML at eval time
                 ▼
          nix/resolve.nix ── which apps, which go where, how to build each
             │                                   │
             ▼                                   ▼
   nix/module.nix (NixOS module)        nix/apps.nix (buildEnv)
   system apps, NixOS options,          ordinary apps
   flatpaks, mx itself,                 = flake output manaxApps.<host>
   AppImage watcher units,                       │
   /etc/manax/state.json                         ▼
             │                       nix build --profile
             ▼                       ~/.local/state/nix/profiles/manax   (no sudo)
   nix build toplevel ─▶ sudo nix-env --set + switch-to-configuration
```

## The Nix side

| File | Role |
|---|---|
| `flake.nix` | exports `packages.default`, `lib.module` and `lib.appsEnv`, plus a devShell |
| `nix/resolve.nix` | parses both TOML files; works out `installed`, `systemApps` and `userApps`; `pkgOf` builds a package per source; `stateFor` produces `state.json` |
| `nix/module.nix` | the NixOS module: system apps, NixOS options (`setAttrByPath`), flatpaks (via nix-flatpak), the `manax` package, `environment.profiles`, the AppImage watcher units, `/etc/manax/state.json` |
| `nix/apps.nix` | `buildEnv` named `manax-apps` with the user apps and `share/manax/state.json` |
| `nix/package.nix` | the Rust build, the `mx` symlink, completions for both names, the agent skill, the nushell autoload file |

Design points:

- **No recursion.** Structure comes only from the TOML files, never from `config`, so
  the module can set options without infinite recursion.
- **One nixpkgs.** `lib.module` builds the manax binary with the system's `pkgs`.
  `manaxApps` uses `nixosConfigurations.<host>.pkgs`, so both halves share nixpkgs,
  overlays and `config`.
- **`state.json` in both places** records each app's source, profile, store path,
  pname, version, `match` names and flatpak id. The CLI uses it for pending changes
  (`↑ ↓`), versions, sizes and stray detection.

## The CLI

| Module | Role |
|---|---|
| `main.rs` | dispatch; commands that need no repo context (completions, `__diff`, ap sync, skill, fk search) run before `Ctx` is built |
| `cli.rs` | clap definitions: commands, aliases, help text (also the source of `docs/commands.md`) |
| `ctx.rs` | finds the repo (flag, env, config file, default) and the host |
| `files.rs` | `Catalog`, `HostCfg` and `Spec` over `toml_edit` (format-preserving), with snapshot and restore |
| `ops.rs` | the commands. `Session` = edit → stage → apply → commit, or restore |
| `disk.rs` | `mx disk`: the store graph (base system / apps / old roots / garbage), mounts, `du` trees, both layouts, bars |
| `clean.rs` | `mx clean`: generations to keep, what each step frees (simulated on the store graph), then nix-env / nix-store --gc |
| `progress.rs` | the progress boxes: nix (`--log-format internal-json`), any other command, a background systemd unit |
| `diff.rs` | the per-app summary after a build (`nix path-info -r --json`) |
| `scan.rs` | finds things outside the config (system GUI apps, `nix profile`, flatpaks, AppImages, `~/.local/bin`) |
| `flake.rs` | `mx flake`: URL normalization, `nix flake show` probing, the no-flake fallbacks, local files and dirs |
| `flatpak.rs` | Flathub search API, short names, installed flatpaks |
| `appimage.rs` | loose AppImages: ELF/squashfs offset, extraction with `unsquashfs`, launcher entries, icons, helper commands, `sync` |
| `apsrc.rs` | AppImage sources: GitHub releases, `.upd_info` parsing, discovery, `refresh` for `mx update` |
| `itself.rs` | manax as an app: version, `info`, `mx remove manax` (flake.nix blocks, `apps.nix` generation) |
| `skill.rs` | installing the agent skill links; `__help-md` |
| `sys.rs` | process helpers (`run`, `capture`, `git`, `nix`), the running state, sizes |
| `ui.rs` | colors, tables (`comfy-table`), `pick`, `confirm`, `ask_line`, `interactive` |

### A change: `Session`

`Session::open` loads both TOML files and keeps their original text. Commands mutate
them and call `touch(path)` for any other file they change (flake.nix, flake.lock,
custom files), which snapshots it. `finish()` then:

1. **Saves** the TOML files and collects every file that actually changed.
2. **Stages** them with `git add`.
3. **Stops here with `-n`.**
4. **Picks the scope.** If the set of system apps (`HostCfg::system_key`) didn't change,
   the scope is `Apps`; otherwise `All`.
5. **Applies** with `apply(ctx, Switch, scope)`:
   - `build_apps`: `nix build --profile ~/.local/state/nix/profiles/manax .#manaxApps.<host>`,
     then the diff summary and the session check.
   - for `All`, `rebuild_system` as well: `nix build` of the toplevel as the user, then
     `sudo nix-env --profile /nix/var/nix/profiles/system --set <path>`, then
     `sudo systemd-run ... switch-to-configuration <verb>`. This mirrors nixos-rebuild,
     but builds without root and shows the progress box.
   - If the system part fails, the app profile is rolled back to the previous
     generation.
6. **On failure** restores every snapshot and re-stages. **On success** commits with
   `manax: <messages>`.

### Progress boxes

Long steps draw a box on stderr, redrawn in place and cleared when done. Every box is
made of rows (`progress::Row`): an icon, a name column as wide as the widest name, a
bar that starts in the same column on every row, a percent column and details, with
log lines under a row as `│`/`└`. A bar is a known fraction, an estimate (`~`), a
sliding block while nothing tells how far along it is, or full and faded when done.
Elapsed time is in the box title. On failure the
box goes away and the full error is printed. Without a terminal, commands just run with
their own output.

- **`nix_build`** runs any nix command (build, `flake lock`/`update`,
  `store prefetch-file`, `profile remove`) with `--log-format internal-json` and parses
  the activity stream:
  - activities: CopyPath 100, FileTransfer 101, CopyPaths 103, Builds 104, Build 105,
    Substitute 108;
  - results: BuildLog 101, SetPhase 104, Progress 105, SetExpected 106.

  The header has paths done, bytes downloaded of the expected total (Realise's
  SetExpected for FileTransfer), speed over the last 4 s and time left. Below it, one
  line per download with its own bar, named after the store path it belongs to
  (following `parent` from FileTransfer up to its Substitute/CopyPath), then
  substitutions that are unpacking. Builds come first, each with a bar, its phase,
  its time and the last line of its log. The bar shows what the build prints itself
  (ninja/meson `[12/345]`, CMake `[ 45%]`), else an estimate (`~`) from that
  package's last successful build: elapsed time against its time then (log lines
  when it was quick). Those are kept in `~/.cache/manax/builds.json`. With no history
  a block slides along the bar. Finished builds stay listed with ✓ and their time while
  there is room, and the header bar counts finished builds plus the running ones'
  progress. As many lines as the
  terminal allows (up to 8), then "+N more". On failure it prints nix's error
  messages, or the tail of the build log.
- **`command_box`** runs any other command (activation, `nix-store --gc`,
  `--optimise`, `flatpak uninstall`): one row with its last lines under it. `Watch`
  can name the row from the output (paths deleted), give it a real bar (`mx clean`
  knows from the store graph how many paths garbage collection deletes) and, when asked, the machine's download
  speed from `/proc/net/dev`. Activation asks for sudo first (`sudo -v`), since the
  box has no terminal input.
- **`follow_unit`** follows a unit that activation started in the background (the
  flatpak installer, made `Type=exec` by the module so the switch doesn't wait for
  it): its journal (`_SYSTEMD_INVOCATION_ID`), what is installed so far, and the bytes
  it downloaded (the unit's `IPIngressBytes` with IP accounting, otherwise the
  machine's).

Replaying a recorded nix log through the renderer:
`MANAX_REPLAY=<log> cargo test replay -- --ignored --nocapture`, where each line is
`<unix seconds>\t<nix line>`.

### Prompts

All questions go through `ui::pick`, `ui::confirm` and `ui::ask_line`, and all of them
check `ui::interactive()` (stdin is a terminal). Each call site chooses its own
no-terminal behavior. The table in [Prompts and scripting](prompts-and-scripting.md)
is the contract.
