# manax

*MAnage NIX.* The command is `mx` (`manax` works too).

Manage the apps on a NixOS machine by **profile**: groups you turn on and off, with a
catalog of every app you know about kept apart from what is actually installed.

Every command edits your nixos-config, rebuilds, and commits on success. If the rebuild
fails, the files go back to how they were, so the config and the system never disagree.

```
❯ mx list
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

Both TOML files are fine to edit by hand; manax keeps your comments and layout.

An app is installed when its profile is on and it isn't in `removed`, or when it's in `extra`.

## Where apps go: fast changes without sudo

Ordinary apps (nixpkgs, flakes, AppImages, custom) live in your own Nix profile,
`~/.local/state/nix/profiles/manax`, which the NixOS module puts on PATH and in menus.
Adding or removing one only evaluates and builds that profile: a few seconds, no sudo,
no system rebuild, and it prints what was added or removed.

Apps that need NixOS (`source = "nixos"`, e.g. steam), flatpaks, and apps marked
`system = true` (`mx add <app> --system`, e.g. nautilus, which other services start
over D-Bus) go into the system, so changing those runs a full rebuild with sudo.
While nix builds, a small box shows what it is downloading and building, and redraws
in place. Afterwards you get one row per app that changed (size, deps) and disk use
before → after. If a build fails, nix's error is printed in full.

manax works out which one a change needs. `mx rebuild` does both;
`mx rebuild apps` only the profile.

## Commands

```sh
mx list [profile|none] [-i]     # overview / one profile as a table / no-profile + strays
mx info <app>                   # source, version, size, where it's declared
mx search <words>               # nixpkgs at your system's revision
mx try <app>...                 # temporary shell, installs nothing

mx add <app> [-p profile]       # catalog + install (alias: adopt)
    --attr wineWow64Packages.staging   --flake github:o/r   --input <existing input>
    --flatpak org.foo.Bar   --appimage <url> [--version v]   --nixos programs.x.enable   --custom
mx install <app>...             # install catalog apps
mx rm <app>...                  # uninstall, keep in catalog
mx forget <app>...              # uninstall and drop from catalog (flake inputs stay)
mx mv <app> <profile|none>      # regroup; never changes what's installed

mx enable <profile>...          # turn a group on
mx disable <profile>... [--keep app,app]
mx profile add <name> [-d text] | mx profile rm <name>
mx ignore <name>... [--undo]    # hide strays from the no-profile list

mx rebuild [switch|boot|test|build|apps]
mx update [input...]            # nix flake update + rebuild (lock restored on failure)
mx undo                         # revert the last manax commit + rebuild

-n / --no-apply                  # any change: edit only, apply later with `mx rebuild`
```

"Strays" are things installed outside manax: GUI apps other NixOS modules install,
`nix profile` installs, hand-installed flatpaks, and loose binaries/AppImages in
`~/.local/bin` or `~/Applications`.

## Setup

In nixos-config's `flake.nix`:

```nix
inputs.manax = { url = "github:<you>/manax"; inputs.nixpkgs.follows = "nixpkgs"; };
inputs.nix-flatpak.url = "github:gmodena/nix-flatpak";      # for flatpak apps
# manax:inputs   <- `mx add --flake` puts new inputs after this line

# in each nixosSystem's modules:
nix-flatpak.nixosModules.nix-flatpak
(manax.lib.module {
  catalog = ./packages/catalog.toml;
  host = ./hosts/${name}/packages.toml;
  inherit inputs;
})
```

and as a flake output, the app profile manax builds without sudo:

```nix
manaxApps = nixpkgs.lib.genAttrs hosts (name: manax.lib.appsEnv {
  inherit (nixosConfigurations.${name}) pkgs;
  catalog = ./packages/catalog.toml;
  host = ./hosts/${name}/packages.toml;
  inherit inputs;
});
```

The module installs the selected apps plus manax (`mx`), adds shell completions for
bash, fish, zsh and nushell, and writes `/etc/manax/state.json` (what the running system was
built with; `mx list` compares against it to show pending changes).

Settings: `--repo` / `MANAX_REPO` / `repo = "..."` in `~/.config/manax/config.toml`
(default `~/nixos-config`), `--host` / `MANAX_HOST` (default: hostname).

## Development

```sh
nix develop            # or direnv: cargo, rustc, clippy, rust-analyzer
cargo build            # dev builds keep only line tables (small target/)
nix build              # the package, with completions
```
