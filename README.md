# pkg

Manage the apps on a NixOS machine by **profile**: groups you turn on and off, with a
catalog of every app you know about kept apart from what is actually installed.

Every command edits your nixos-config, rebuilds, and commits on success. If the rebuild
fails, the files go back to how they were, so the config and the system never disagree.

```
❯ pkg list
 desktop      on  11/11  Everyday GUI apps
   ● helium   ● kitty   ● ghostty   ● nautilus   ● imv   ● mpv   ● vesktop   ● proton-pass
   ● pavucontrol   ● satty   ● gearlever

 media        off   1/3  Graphics, video and streaming
   ✗ krita   ✗ obs-studio   ● gimp

 no-profile   ⚠       2  apps not in any profile
   ● sl   ⚠ t3

 ● installed  ✗ not installed  ↑ installs on rebuild  ↓ removed on rebuild
```

## Files (in your nixos-config)

| File | What it holds |
|---|---|
| `packages/catalog.toml` | every app, grouped in profiles (one profile per app), and how to get non-nixpkgs apps |
| `hosts/<host>/packages.toml` | this machine: `profiles` that are on, apps `removed` from them, `extra` apps installed on their own, `ignore`d strays |
| `packages/custom/<app>.nix` | apps that need a Nix expression (`source = "custom"`) |

Both TOML files are fine to edit by hand; `pkg` keeps your comments and layout.

An app is installed when its profile is on and it isn't in `removed`, or when it's in `extra`.

## Where apps go: fast changes without sudo

Ordinary apps (nixpkgs, flakes, AppImages, custom) live in your own Nix profile,
`~/.local/state/nix/profiles/pkg`, which the NixOS module puts on PATH and in menus.
Adding or removing one only evaluates and builds that profile: a few seconds, no sudo,
no system rebuild, and it prints what was added or removed.

Apps that need NixOS (`source = "nixos"`, e.g. steam), flatpaks, and apps marked
`system = true` (`pkg add <app> --system`, e.g. nautilus, which other services start
over D-Bus) go into the system, so changing those runs a full rebuild with sudo.
`pkg` works out which one a change needs. `pkg rebuild` does both;
`pkg rebuild apps` only the profile.

## Commands

```sh
pkg list [profile|none] [-i]     # overview / one profile as a table / no-profile + strays
pkg info <app>                   # source, version, size, where it's declared
pkg search <words>               # nixpkgs at your system's revision
pkg try <app>...                 # temporary shell, installs nothing

pkg add <app> [-p profile]       # catalog + install (alias: adopt)
    --attr wineWow64Packages.staging   --flake github:o/r   --input <existing input>
    --flatpak org.foo.Bar   --appimage <url> [--version v]   --nixos programs.x.enable   --custom
pkg install <app>...             # install catalog apps
pkg rm <app>...                  # uninstall, keep in catalog
pkg forget <app>...              # uninstall and drop from catalog (flake inputs stay)
pkg mv <app> <profile|none>      # regroup; never changes what's installed

pkg enable <profile>...          # turn a group on
pkg disable <profile>... [--keep app,app]
pkg profile add <name> [-d text] | pkg profile rm <name>
pkg ignore <name>... [--undo]    # hide strays from the no-profile list

pkg rebuild [switch|boot|test|build|apps]
pkg update [input...]            # nix flake update + rebuild (lock restored on failure)
pkg undo                         # revert the last pkg commit + rebuild

-n / --no-apply                  # any change: edit only, apply later with `pkg rebuild`
```

"Strays" are things installed outside pkg: GUI apps other NixOS modules install,
`nix profile` installs, hand-installed flatpaks, and loose binaries/AppImages in
`~/.local/bin` or `~/Applications`.

## Setup

In nixos-config's `flake.nix`:

```nix
inputs.pkg = { url = "github:<you>/pkg"; inputs.nixpkgs.follows = "nixpkgs"; };
inputs.nix-flatpak.url = "github:gmodena/nix-flatpak";      # for flatpak apps
# pkg:inputs   <- `pkg add --flake` puts new inputs after this line

# in each nixosSystem's modules:
nix-flatpak.nixosModules.nix-flatpak
(pkg.lib.module {
  catalog = ./packages/catalog.toml;
  host = ./hosts/${name}/packages.toml;
  inherit inputs;
})
```

and as a flake output, the app profile `pkg` builds without sudo:

```nix
pkgApps = nixpkgs.lib.genAttrs hosts (name: pkg.lib.appsEnv {
  inherit (nixosConfigurations.${name}) pkgs;
  catalog = ./packages/catalog.toml;
  host = ./hosts/${name}/packages.toml;
  inherit inputs;
});
```

The module installs the selected apps plus `pkg` and `nh`, adds shell completions for
bash, fish, zsh and nushell, and writes `/etc/pkg/state.json` (what the running system was
built with; `pkg list` compares against it to show pending changes).

Settings: `--repo` / `PKG_REPO` / `repo = "..."` in `~/.config/pkg/config.toml`
(default `~/nixos-config`), `--host` / `PKG_HOST` (default: hostname).

## Development

```sh
nix develop            # or direnv: cargo, rustc, clippy, rust-analyzer
cargo build            # dev builds keep only line tables (small target/)
nix build              # the package, with completions
```
