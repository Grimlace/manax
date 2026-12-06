# Sources

Every catalog app has a `source`. When an app has no `[apps.<name>]` entry, it is the
nixpkgs attribute of the same name.

| Source | Command | Goes into | Catalog keys |
|---|---|---|---|
| `nixpkgs` | `mx add <attr>` | app profile | `attr` (when it differs from the name) |
| `flake` | `mx flake add <thing>`, `mx add <app> --flake <url>` / `--input <name>` | app profile | `input`, `package` |
| `custom` | `mx flake add ./file.nix`, `mx add <app> --custom` | app profile | — (`packages/custom/<app>.nix`) |
| `appimage` | `mx ap keep <app> [source]`, `mx add <app> --appimage <url>` | app profile | `url`, `hash`, `version`, `repo`, `asset` |
| `flatpak` | `mx fk add <name>`, `mx add <app> --flatpak <id>` | system | `id`, `origin` |
| `nixos` | `mx add <app> --nixos <option>`, `mx flake add <url> --module` | system | `enable`, `match`, `input` + `module`, `settings` (`mx set`) |

Add `system = true` (`--system`) to put an app-profile app into the system instead.

## nixpkgs

```sh
mx search ripgrep              # searches the nixpkgs revision your system uses
mx add ripgrep -p shell
mx add wine --attr wineWow64Packages.staging -p gaming
mx try cowsay                  # a temporary shell with it; nothing is installed
```

manax checks that the attribute exists before it changes anything.

## Flakes, GitHub repos and URLs

`mx flake add` accepts anything that points at code:

| You give | manax does |
|---|---|
| `github:owner/repo`, `https://github.com/owner/repo`, `owner/repo`, any flake URL | adds a flake input, then the app |
| a GitHub repo **without** a `flake.nix` | offers, in order: the nixpkgs package of that name, an AppImage from the latest release, then a starter `packages/custom/<name>.nix` for you to fill in |
| `./file.nix` | copies it to `packages/custom/<name>.nix` |
| `./dir` with a `flake.nix` | copies it to `flakes/<name>/` and adds it as a `path:` input |

Details:

- **The new input:** written below the `# manax:inputs` line in flake.nix. If the flake
  has a `nixpkgs` input, manax adds `inputs.nixpkgs.follows = "nixpkgs"`, so you get one
  nixpkgs and smaller downloads.
- **Several packages:** manax lists them and asks which ones you want. Choose up front
  with `--package <attr>` (repeatable).
- **Looking first:** `mx flake show <thing>` lists what a flake offers without adding
  anything. `mx flake ls` lists the inputs in your flake.
- **Removing the last app of an input:** `mx remove` asks whether to drop the input from
  flake.nix as well. It only drops one-line inputs; multi-line ones you remove by hand.

## Your own `.nix` files (`custom`)

Files in `packages/custom/<app>.nix` can be written in either of two styles:

```nix
# nixpkgs style, called with callPackage (can also take `inputs`)
{ lib, stdenv, fetchFromGitHub, ... }:
stdenv.mkDerivation { pname = "tool"; version = "1.0"; src = ...; }
```

```nix
# manax style
{ pkgs, lib, inputs, ... }:
pkgs.writeShellScriptBin "hello" "echo hi"
```

`mx flake add ./tool.nix -p dev` copies the file in and adds it. When a repo has no
flake, manax can write a starter file for you. It asks first; `--yes` skips the
question.

## Flatpaks

Flatpaks need [nix-flatpak](https://github.com/gmodena/nix-flatpak)'s NixOS module in
your flake. The manax module turns on `services.flatpak` once at least one flatpak is
declared.

```sh
mx fk search roblox
mx fk add sober -p gaming      # short name: the last part of org.vinegarhq.Sober
mx fk ls                       # declared and installed flatpaks
mx fk rm sober                 # also works for flatpaks installed by hand
```

Searches go to the Flathub API. A short name that matches exactly is used directly.
Otherwise manax shows the matches and asks.

## AppImages

AppImages have their own page: [AppImages](appimages.md).

## NixOS options (`nixos`)

Some apps are better installed through their NixOS module, because it also sets up
firewall rules, udev rules, 32-bit libraries and so on:

```sh
mx add steam --nixos programs.steam.enable -p gaming
mx add gamemode --nixos programs.gamemode.enable -p gaming
```

Each listed option is set to `true`. `match` lists names that `mx list` recognizes the
app by. It defaults to the app name.

### Options: `mx set`

Any NixOS-option app can carry more options than `enable`. `mx set` lists, shows and
changes them; they are stored under `[apps.<name>.settings]` and set only while the app
is installed:

```sh
mx set steam                                   # every option under programs.steam
mx set steam remotePlay.openFirewall           # one option: type, default, description
mx set steam remotePlay.openFirewall true      # set it (and rebuild)
mx set steam remotePlay.openFirewall --unset   # back to the default
```

An option name is first tried relative to the app (`programs.steam.` + the name), then
as a full path (`services.upower.enable`), and nix is asked which one exists before
anything is saved. Values are TOML: `true`, `3`, `"text"`, `["a", "b"]`,
`{ key = "v" }`; anything that isn't valid TOML is taken as text. For Nix expressions
(`pkgs.foo`, functions, `mkForce`) write a module by hand instead.

## NixOS modules from flakes

A flake can ship a NixOS module instead of (or besides) packages: a shell like dux,
a service, a game launcher with system tweaks. manax can import it, turn it on and set
its options:

```sh
mx flake show github:duxlabs-dev/dux-shell                   # lists its NixOS modules
mx flake add github:duxlabs-dev/dux-shell --module dank-material-shell --name dux-shell -p desktop
mx set dux-shell systemd.enable true
```

`mx flake add`:

1. picks the module: the one given to `--module`, the only one, or asks. When a flake
   has packages and modules and you give neither `--package` nor `--module`, it asks
   which you want;
2. reuses a flake input that already points at the URL (whatever its name), or adds
   one;
3. refuses when your config already imports that module by hand. A module can't be
   imported twice: delete that import (and its settings) first, then add it and move
   the settings to `mx set`;
4. asks nix which `enable` options the module declares (under `programs`, `services`,
   `hardware`, `virtualisation`, `security`) and turns that one on, or asks when there
   are several.

```toml
[apps.dux-shell]
source = "nixos"
input = "dms"
module = "dank-material-shell"          # inputs.dms.nixosModules.dank-material-shell
enable = ["programs.dank-material-shell.enable"]

[apps.dux-shell.settings]
"programs.dank-material-shell.systemd.enable" = true
```

The module is imported only while the app is installed. Removing the app drops the
import and the settings, and offers to remove the flake input if nothing else uses it.
