# Setting up manax on a machine

manax is a flake. It plugs into a NixOS flake ("nixos-config") as an input, a NixOS
module, and one extra flake output. The commands then edit that repo.

## 1. flake.nix

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # manax:begin input
    manax = { url = "github:Grimlace/manax"; inputs.nixpkgs.follows = "nixpkgs"; };
    # manax:end input
    nix-flatpak.url = "github:gmodena/nix-flatpak";   # only needed for flatpak apps
    # manax:inputs   <- `mx flake add` / `mx add --flake` insert new inputs after this line
  };

  outputs = { nixpkgs, manax, nix-flatpak, ... }@inputs:
    let
      hosts = [ "myhost" ];   # or read the folders in ./hosts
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
      # the app profile manax builds without sudo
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

The `# manax:inputs` comment line is required inside `inputs = { ... }`. Without it
manax can't add flake inputs. The `# manax:begin <part>` / `# manax:end <part>` lines
(input, module, output) let `mx remove manax` cut manax out again; it refuses without
them.

## 2. The two TOML files

`packages/catalog.toml` (shared by all hosts):

```toml
[profiles.desktop]
description = "Everyday GUI apps"
apps = ["firefox", "kitty", "helium"]

[profiles.gaming]
description = "Games and launchers"
apps = ["steam", "sober"]

# Only apps that aren't a plain nixpkgs attribute of the same name need an entry:
[apps.helium]
source = "flake"
input = "helium"          # flake input name [default: the app name]
package = "default"       # packages.<system>.<package> [default: default]

[apps.steam]
source = "nixos"
enable = ["programs.steam.enable"]
match = ["steam"]         # names to recognise it by in `mx list`

[apps.sober]
source = "flatpak"
id = "org.vinegarhq.Sober"

# also: source = "appimage" (url, hash, version), source = "custom"
# (packages/custom/<app>.nix), attr = "wineWow64Packages.staging", system = true
```

`hosts/<host>/packages.toml` (one per machine; `<host>` = hostname):

```toml
profiles = ["desktop", "gaming"]   # profiles that are on
removed = []                       # apps of those profiles NOT installed here
extra = []                         # apps installed on their own
ignore = []                        # names hidden from `mx list`
```

`packages/custom/<app>.nix` can be written in two ways. One is nixpkgs style, which is
called with callPackage:
`{ stdenv, fetchFromGitHub, ... }: stdenv.mkDerivation { ... }`
The other is `{ pkgs, lib, inputs, ... }: <package>`.

## 3. First run

```sh
cd ~/nixos-config && git add -A        # flakes only see files git knows about
manax rebuild                          # or: nix run github:Grimlace/manax -- rebuild
```

The first rebuild needs sudo. It installs `mx`/`manax` system-wide and builds the app
profile. **Log out and back in once**, so PATH and app launchers include
`~/.local/state/nix/profiles/manax`.

Optional:
- Teach coding agents: `mx skill install`
- Shell completions are installed for bash, fish, zsh and nushell.

## Settings

| What | How | Default |
|---|---|---|
| repo | `--repo DIR`, `MANAX_REPO`, or `repo = "..."` in `~/.config/manax/config.toml` | `~/nixos-config` |
| host | `--host NAME`, `MANAX_HOST` | this machine's hostname |

## A new machine in the same repo

1. `hosts/<newhost>/default.nix` (+ `hardware-configuration.nix`), as for any NixOS host.
2. `hosts/<newhost>/packages.toml` with the profiles that machine wants.
3. Add the host to `hosts` in flake.nix (if it's listed by hand), `git add`, then
   `mx rebuild` on that machine.

## What the module does

- Installs the system part (NixOS-option apps, flatpaks, `system = true` apps) and manax.
- Puts the app profile on PATH / XDG_DATA_DIRS (`environment.profiles`).
- Writes `/etc/manax/state.json`, which `mx list` uses to show pending changes (↑ ↓).
- Adds the user units `manax-appimages.path`/`.service`. They move finished `*.AppImage`
  downloads to `~/AppImages` and keep their launcher entries in sync.
