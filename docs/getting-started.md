# Getting started

## What you need

- NixOS with flakes enabled, configured from a git repository. manax calls it
  "nixos-config" and looks for it at `~/nixos-config` by default (see [Settings](#settings)).
- `nixosConfigurations.<hostname>` in that flake, and a folder `hosts/<hostname>/` in
  the repo. manax keeps the machine's app list there.

## 1. Add manax to `flake.nix`

manax plugs in at three places: a flake **input**, a NixOS **module** and one extra flake
**output**. Mark each one with `# manax:begin <part>` / `# manax:end <part>` comment
lines. `mx remove manax` uses those marks to cut manax out cleanly later.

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
      hosts = [ "myhost" ];   # or every folder in ./hosts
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

Notes:

- **`inputs.nixpkgs.follows`**: manax builds its own binary with your nixpkgs, so it
  doesn't add a second nixpkgs.
- **`inherit inputs`**: lets catalog apps refer to flake inputs.
- **`# manax:inputs`**: needed for `mx flake add` and `mx add --flake`.
- **`rec`**: the output needs it, because `manaxApps` uses
  `nixosConfigurations.<host>.pkgs`. The app profile is built with exactly the system's
  nixpkgs and overlays.

## 2. First profile and first rebuild

```sh
cd ~/nixos-config
nix run github:Grimlace/manax -- profile add desktop -d "Everyday GUI apps"
nix run github:Grimlace/manax -- add firefox -p desktop -n   # -n: edit only
git add -A                                                   # flakes only see files git knows
nix run github:Grimlace/manax -- rebuild                     # asks for sudo once
```

The first command creates `packages/catalog.toml` and `hosts/<hostname>/packages.toml`.
The rebuild installs `mx` and `manax` system-wide.

**Log out and back in once.** The app profile reaches `PATH` and your app launcher
through the login environment. Until you log in again, apps manax installs don't show
up in that session. manax warns you when this is the case.

## 3. Optional extras

- `mx skill install` teaches coding agents to use manax (see
  [Prompts and scripting](prompts-and-scripting.md#coding-agents)).
- Shell completions for bash, fish, zsh and nushell come with the package. Nushell
  loads them from `vendor/autoload`.
- Already have apps installed some other way? `mx list` shows them, under "outside
  manax". Adopt one into a profile with `mx add <name> -p <profile>`, or hide it with
  `mx ignore <name>`.

## Settings

| What | How | Default |
|---|---|---|
| repo | `--repo DIR`, `MANAX_REPO`, or `repo = "..."` in `~/.config/manax/config.toml` | `~/nixos-config` |
| host | `--host NAME`, `MANAX_HOST` | this machine's hostname |

## A second machine in the same repo

1. Create `hosts/<newhost>/default.nix` (plus `hardware-configuration.nix`), as for any
   NixOS host.
2. Create `hosts/<newhost>/packages.toml` with the profiles that machine wants:
   ```toml
   profiles = ["desktop", "dev"]
   removed = []
   extra = []
   ignore = []
   ```
3. Add the host to `hosts` in flake.nix if you list hosts by hand, then `git add`.
4. On that machine, run `nixos-rebuild switch --flake ~/nixos-config#<newhost>` once
   (or `nix run github:Grimlace/manax -- rebuild`). After that, use `mx`.

The catalog is shared, so every machine sees the same apps and profiles. Each machine
only decides which of them it installs.
