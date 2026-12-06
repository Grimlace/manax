# manax

*MAnage NIX* — apps on NixOS, by profile. The command is `mx` (`manax` works too).

manax gives a NixOS flake a package-manager feel without giving up declarative config:

- **Profiles**: apps are grouped (desktop, dev, gaming, ...) and you turn whole groups on
  and off per machine, or single apps within them.
- **A catalog separate from what's installed**: uninstalling keeps an app in the catalog,
  ready to install again; the same catalog serves every machine.
- **Every source in one place**: nixpkgs, flakes, GitHub repos, `.nix` files you wrote,
  Flathub, AppImages, and NixOS-module apps like Steam.
- **Commits, not drift**: each command edits your nixos-config, builds, applies and
  `git commit`s. If the build fails, the files go back as they were.
- **Fast and sudo-free for most apps**: ordinary apps live in a user Nix profile, so
  adding one rebuilds that profile in seconds instead of the whole system.
- **Readable output**: tables, in-place progress boxes (every download with its bar, speed and time
  left; builds; activation; flatpak installs), and a
  per-app summary (size, dependencies, disk use before → after) instead of a wall of
  store paths.
- **Sees everything**: `mx list` also shows AppImages, flatpaks and `nix profile`
  installs made by hand, and `mx remove` removes those too.

```
❯ mx list
╭───────────┬─────┬───────────┬───────────────────────────────────────────────────╮
│ profile   ┆     ┆ installed ┆ apps                                              │
╞═══════════╪═════╪═══════════╪═══════════════════════════════════════════════════╡
│ desktop   ┆ on  ┆       5/5 ┆ Everyday GUI apps                                 │
│           ┆     ┆           ┆ ● firefox   ● kitty   ● nautilus   ● mpv   ● imv  │
│ media     ┆ off ┆       1/3 ┆ Graphics, video and streaming                     │
│           ┆     ┆           ┆ ✗ krita   ✗ obs-studio   ● gimp                   │
│ gaming    ┆ on  ┆       2/2 ┆ Games and launchers                               │
│           ┆     ┆           ┆ ● steam   ● sober                                 │
│ appimages ┆ —   ┆         1 ┆ ~/AppImages, in your app launcher                 │
│           ┆     ┆           ┆ ● some-app                                        │
╰───────────┴─────┴───────────┴───────────────────────────────────────────────────╯
 ● installed  ✗ not installed  ⚠ not in the config  ↑ installs on rebuild  ↓ removed on rebuild
```

## Requirements

- NixOS with flakes, configured from a git repository ("nixos-config", default
  `~/nixos-config`)
- `nixosConfigurations.<hostname>` in that flake and a folder `hosts/<hostname>/` in the
  repo (manax keeps the machine's app list there)

## Setup

### 1. Wire it into your flake

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # manax:begin input
    manax = { url = "github:Grimlace/manax"; inputs.nixpkgs.follows = "nixpkgs"; };
    # manax:end input
    nix-flatpak.url = "github:gmodena/nix-flatpak";   # only if you want flatpaks
    # manax:inputs   <- keep this line: `mx flake add` puts new inputs below it
  };

  outputs = { nixpkgs, manax, nix-flatpak, ... }@inputs:
    let
      hosts = [ "myhost" ];
      mkHost = name: nixpkgs.lib.nixosSystem {
        specialArgs = { inherit inputs; };
        modules = [
          ./hosts/${name}
          nix-flatpak.nixosModules.nix-flatpak
          # manax:begin module
          (manax.lib.module {
            catalog = ./packages/catalog.toml;
            host = ./hosts/${name}/packages.toml;
            inherit inputs;
          })
          # manax:end module
        ];
      };
    in rec {
      nixosConfigurations = nixpkgs.lib.genAttrs hosts mkHost;

      # manax:begin output
      # the user profile with ordinary apps, which manax builds without sudo
      manaxApps = nixpkgs.lib.genAttrs hosts (name: manax.lib.appsEnv {
        inherit (nixosConfigurations.${name}) pkgs;
        catalog = ./packages/catalog.toml;
        host = ./hosts/${name}/packages.toml;
        inherit inputs;
      });
      # manax:end output
    };
}
```

The `# manax:begin/end` comment lines mark manax's three parts so `mx remove manax` can
take it out again cleanly (see [Removing manax](#removing-manax)).

### 2. Create a profile and do the first rebuild

```sh
cd ~/nixos-config
nix run github:Grimlace/manax -- profile add desktop -d "Everyday GUI apps"
nix run github:Grimlace/manax -- add firefox -p desktop -n   # -n: edit only, apply below
nix run github:Grimlace/manax -- rebuild                     # asks for sudo once
```

The first command creates `packages/catalog.toml` and `hosts/<hostname>/packages.toml`.
The rebuild installs `mx` system-wide. **Log out and back in once** so your session picks
up the app profile (PATH and app launchers). From then on, just use `mx`.

### 3. Optional

- `mx skill install` teaches coding agents to use manax (see [Coding agents](#coding-agents)).
- Shell completions for bash, fish, zsh and nushell come with the package.

## Usage

### Find and install

```sh
mx search ripgrep                  # nixpkgs, at the revision your system uses
mx add ripgrep -p shell            # into the catalog, profile `shell`, and installed
mx try cowsay                      # a temporary shell with it; nothing installed

mx fk search roblox                # Flathub
mx fk add sober -p gaming          # short names: sober = org.vinegarhq.Sober

mx flake add github:owner/repo -p dev        # any flake, GitHub URL or flake URL
mx flake add ./my-tool.nix -p dev            # a package you wrote (copied into the repo)
mx flake show github:owner/repo              # what it offers, without adding

mx add steam --nixos programs.steam.enable -p gaming   # apps that are NixOS options
mx flake add github:owner/shell --module -p desktop   # a NixOS module from a flake
mx set steam remotePlay.openFirewall true             # an option of a NixOS app
mx add wine --attr wineWow64Packages.staging -p gaming # attr differs from the name
```

`mx flake add` takes anything:

| You give | manax does |
|---|---|
| `github:o/r`, `https://github.com/o/r`, any flake URL | adds a flake input (following your nixpkgs) and the app; asks which package if there are several |
| a GitHub repo **without** `flake.nix` | offers nixpkgs, then an AppImage from its latest release, then a starter `packages/custom/<name>.nix` to fill in |
| `./file.nix` | copies it to `packages/custom/` (`{ stdenv, fetchurl, ... }:` callPackage style, or `{ pkgs, lib, inputs, ... }:`) |
| `./dir` with a `flake.nix` | copies it to `flakes/<name>/` and adds it as a path input |

When a name matches several things, manax shows a numbered list and asks (several
numbers, `a` for all, Enter to cancel). It also asks instead of assuming when:

- a new app has no `-p`: which profile (or none)
- `-p` names a profile that doesn't exist yet: create it?
- a repo has no flake, nixpkgs entry or AppImage: write a starter package? (`--yes` = yes)
- a release has several AppImages: which one
- you remove the last app of a flake input: drop the input from flake.nix too?

Without a terminal (scripts, agents) it never waits: no profile, new profiles are
created, nothing is written without `--yes`, inputs stay.

### Remove

```sh
mx uninstall gimp                  # off this machine, stays in the catalog (alias: un)
mx install gimp                    # and back
mx remove gimp                     # uninstall and drop from the catalog (alias: rm)
mx remove some-app                 # also AppImages, hand-installed flatpaks, nix profile installs
```

### Organize

```sh
mx list                            # all profiles; long ones are cut: mx list <profile>
mx list media                      # one profile: source, version, size per app
mx list none                       # apps without a profile, and things installed outside manax
mx info gimp                       # where it comes from, version, size, where it's declared

mx mv gimp media                   # regroup; never installs or uninstalls
mx disable media                   # uninstall the whole group...
mx disable media --keep gimp       # ...except some apps
mx enable media
mx profile add music -d "Players and tools"
mx ignore some-dependency          # hide something from `mx list`
mx disk                            # where the disk space goes: disks, folders, what the Nix store holds
mx disk -l                         # like dust: the biggest folders anywhere
mx clean                           # old generations (keeps the newest), garbage; sizes first, asks
mx disk ~/Games                    # one folder as a tree
```

### Rebuild, update, undo

```sh
mx rebuild                         # apply the config as it is (after hand edits)
mx rebuild apps                    # only the app profile: no sudo
mx rebuild build                   # only check that it builds
mx update                          # nix flake update + rebuild (lock restored on failure)
mx update helium                   # one input
mx undo                            # revert the last manax commit and rebuild
mx -n add something                # any change: edit and stage only, apply later
```

All commands and options: `mx --help`, `mx <command> --help`, or the [command reference](docs/commands.md).

**Full documentation is in [docs/](docs/README.md)**: concepts, every source, the file
format, AppImages, prompts and scripting, architecture and development.

## How it works

Two files in your repo hold everything:

| File | What it holds |
|---|---|
| `packages/catalog.toml` | every app you know about, grouped in profiles (one profile per app), and where non-nixpkgs apps come from |
| `hosts/<host>/packages.toml` | this machine: `profiles` that are on, apps `removed` from them, `extra` apps installed on their own, `ignore`d names |

An app is installed when its profile is on and it isn't in `removed`, or when it's in
`extra`. Both files are fine to edit by hand; manax keeps comments and layout. Run
`mx rebuild` afterwards.

```toml
# packages/catalog.toml
[profiles.gaming]
description = "Games and launchers"
apps = ["steam", "sober"]

[profiles.desktop]
description = "Everyday GUI apps"
apps = ["helium", "kitty"]

[apps.steam]                  # only apps that aren't plain nixpkgs attributes need this
source = "nixos"
enable = ["programs.steam.enable"]

[apps.sober]
source = "flatpak"
id = "org.vinegarhq.Sober"

[apps.helium]
source = "flake"
input = "helium"
```

Apps end up in one of two places, and manax picks what a change needs:

- **Your app profile**, `~/.local/state/nix/profiles/manax`: nixpkgs, flakes, AppImages
  and custom packages. The NixOS module puts it on PATH and in launchers. Changing it
  takes seconds and needs no sudo.
- **The system**: apps that are NixOS options, flatpaks, and apps marked `system = true`
  (`mx add <app> --system`, for apps other services start over D-Bus). Changing these runs
  a system rebuild, which asks for sudo only to activate it.

`/etc/manax/state.json` records what the running system was built with, so `mx list`
can show changes that are saved but not applied yet (↑ ↓).

## AppImages

A finished download ending in `.AppImage` in `~/Downloads` is moved to `~/AppImages` by a
systemd user unit that watches the folder (nothing polls). Every AppImage there gets a
launcher entry and icon taken from inside it, so app launchers find it. Deleting the file
removes the entry; a newer download of the same app replaces the older one; commands the
app installed in `~/.local/bin` are kept pointing at it.

```sh
mx ap ls                           # what's there
mx ap keep some-app -p tools       # make it declarative: finds its source, see below
mx ap keep some-app owner/repo     # ...or say where it comes from
mx ap remove some-app
```

`mx ap keep` (alias `declare`) moves a loose AppImage into the config, so a fresh
install downloads it again. It needs a source:

| Source | What happens |
|---|---|
| left out | read from the update info inside the AppImage, else looked up on GitHub (a repo whose latest release has this same file); in a terminal it confirms, or asks you |
| `owner/repo`, `github:owner/repo`, a GitHub URL or release download link | the file from its latest release; **`mx update` moves to newer releases** |
| any other download URL | pinned to that file |

The catalog keeps `repo` and `asset` (the file name, `*` for the version) next to the
pinned `url`/`hash`, so the config stays reproducible and `mx update` (or
`mx update some-app`) only changes it when a new release is out.


## Removing manax

manax is an app like the others: `mx info manax` shows its version and the commit your
flake locks, `mx update manax` updates it, and `mx remove manax` takes it out. It asks
what to do with the apps it manages:

- **keep them**: each host gets `hosts/<host>/apps.nix`, a plain NixOS module with
  `environment.systemPackages`, the NixOS options (`programs.steam.enable = true;`) and
  flatpaks. Your machine keeps every app, now as system packages.
- **remove them too**: they're uninstalled with manax.

Either way it removes the marked blocks from flake.nix, moves the TOML files to
`packages/manax.old/`, rebuilds, commits, then deletes the app profile and the skill
links. One commit: `git revert` it and rebuild to bring manax back. AppImages in
`~/AppImages` stay.

## Coding agents

`skill/manax/` is an [Agent Skills](https://agentskills.io) skill: it tells coding agents
what manax does, which command fits which request, and how to use it safely without a
terminal (exact choices instead of prompts, `-n` when sudo is needed, re-login). The
package adds a command reference generated from `--help`.

```sh
mx skill install     # link it into ~/.agents/skills, and ~/.claude, ~/.codex, ~/.gemini, ~/.copilot if present
mx skill status
mx skill uninstall
```

## Settings

| What | How | Default |
|---|---|---|
| repo | `--repo DIR`, `MANAX_REPO`, or `repo = "..."` in `~/.config/manax/config.toml` | `~/nixos-config` |
| host | `--host NAME`, `MANAX_HOST` | this machine's hostname |

## Development

```sh
nix develop            # or direnv: cargo, rustc, clippy, rust-analyzer
cargo build
nix build              # the package, with completions and the skill
```

To try local changes in your nixos-config without pushing:
`mx rebuild` won't see them, but
`nixos-rebuild build --flake ~/nixos-config --override-input manax ~/path/to/manax` will.

## License

[Apache License 2.0](LICENSE)
