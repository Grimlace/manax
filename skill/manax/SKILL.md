---
name: manax
description: Install, uninstall, find and organize apps on a NixOS machine with manax (command `mx`, also `manax`). Use when the user asks to install/remove/update an app or CLI tool, add something from nixpkgs, a flake, a GitHub repo, Flathub or an AppImage, see what's installed, group apps into profiles, rebuild the system, or set manax up on a machine. Prefer it over editing NixOS config files or running nix-env/nix profile/flatpak by hand.
---

# manax (`mx`)

manax manages a NixOS machine's apps **declaratively, through the user's nixos-config git
repo** (default `~/nixos-config`). Every changing command:

1. edits two TOML files in the repo,
2. builds and applies the result,
3. `git commit`s on success (message `manax: ...`), or puts the files back on failure.

So the repo and the machine always agree, and `mx undo` reverts the last change.

## The model

- `packages/catalog.toml`: **every app the user knows about**, grouped into **profiles**
  (one profile per app), plus where non-nixpkgs apps come from. Being in the catalog does
  not mean installed.
- `hosts/<host>/packages.toml`: **what this machine installs**: `profiles` that are on,
  apps `removed` from them, `extra` apps installed alone, `ignore`d names.
- Apps go to one of two places:
  - **app profile** `~/.local/state/nix/profiles/manax`: plain packages (nixpkgs, flakes,
    AppImages, custom). Builds in seconds, **no sudo**.
  - **system**: apps that need NixOS (`source = "nixos"`, e.g. steam), flatpaks, and apps
    marked `system = true`. Activating needs **sudo**.
  `mx info <app>` shows which ("goes into").
- Outside the config, manax also sees and can remove: AppImages in `~/AppImages` (each
  gets a launcher entry; finished downloads in `~/Downloads` are moved there
  automatically), flatpaks and `nix profile` installs made by hand, loose files in
  `~/.local/bin`. `mx list` shows all of it.

## Rules for agents

- **Read before you change.** Safe, read-only: `mx list`, `mx list <profile>`,
  `mx info <app>`, `mx search <words>`, `mx fk search <words>`, `mx flake show <thing>`,
  `mx flake ls`, `mx ap ls`, `mx fk ls`, `mx disk`, `mx rebuild build`.
- **Changing commands commit to the user's repo and change the machine.** Do what the
  user asked, nothing more. Ask before `remove`, `disable`, `profile rm`, `update`, `undo`.
- **No terminal = no questions.** When a name is ambiguous, manax prints a numbered table
  and exits with an error instead of asking. Rerun with an exact choice:
  - flatpak: the full app id (`mx fk add org.vinegarhq.Sober`)
  - flake with several packages: `mx flake add <thing> --package <attr>` (repeatable)
  - repo without a flake: `mx flake add <thing> --yes` (accepts nixpkgs / the AppImage
    release, else writes a starter package; without `--yes` nothing is written)
  - **always pass `-p <profile>`** for new apps: without a terminal manax can't ask and
    adds the app with no profile. A `-p` that doesn't exist yet is created.
  - `mx remove manax` only runs in a terminal; tell the user to run it.
- **sudo.** App-profile changes need no sudo. System changes (see "goes into") stop at
  the sudo prompt, which an agent can't answer. For those, use `mx -n <command>` (edits
  and stages the config, applies nothing), then ask the user to run `mx rebuild`.
- **New apps reach PATH and launchers at login.** In the current session run them by
  path (`~/.local/state/nix/profiles/manax/bin/<cmd>`) or with `mx try <app>`. If manax
  warns "this session doesn't use the app profile yet", tell the user to log out and in.
- **Don't edit the TOML files or flake.nix by hand** for things manax can do. If you
  must (e.g. a description), keep the layout; manax keeps comments.
- The repo is the user's: don't push it, and don't commit unrelated files.

## Picking the right command

| The user wants | Command |
|---|---|
| an app from nixpkgs | `mx search <words>` → `mx add <attr> -p <profile>` |
| a nixpkgs attr that differs from the name | `mx add <name> --attr <attr.path> -p <profile>` |
| something from a flake / GitHub repo / URL | `mx flake show <thing>` → `mx flake add <thing> -p <profile>` |
| a `.nix` file they wrote, or a local flake dir | `mx flake add ./file.nix` / `mx flake add ./dir` (copied into the repo) |
| a Flathub app | `mx fk search <words>` → `mx fk add <name or id> -p <profile>` |
| a NixOS-module app (steam, ...) | `mx add steam --nixos programs.steam.enable -p gaming` |
| a NixOS module from a flake (a shell, a service) | `mx flake show <url>` → `mx flake add <url> --module [name] -p <profile>` (refuses if their config already imports it) |
| options of a NixOS-option or module app | `mx set <app>` (list) · `mx set <app> <option> <value>` · `--unset` |
| keep a downloaded AppImage for good | `mx ap keep <app> -p <profile>` (finds the source; else add `owner/repo` or a URL) |
| update AppImages that follow a GitHub repo | `mx update` or `mx update <app>` |
| install an app already in the catalog | `mx install <app>` |
| uninstall but remember it | `mx uninstall <app>` |
| uninstall and forget it (also non-nix things) | `mx remove <app>` |
| what version of manax, where it comes from | `mx info manax` |
| stop using manax (keeps or removes the apps) | `mx remove manax` (user runs it) |
| move an app to another group | `mx mv <app> <profile>` (never installs/uninstalls) |
| turn a group on/off | `mx enable <profile>` / `mx disable <profile> [--keep a,b]` |
| apply hand edits to the config | `mx rebuild` (`apps` = app profile only, `build` = just check) |
| update everything / one input | `mx update` / `mx update <input>` |
| revert the last manax change | `mx undo` |
| try something without installing | `mx try <app>` |
| what takes disk space | `mx disk` (read-only), `mx disk -l`, `mx disk <folder>` |
| free disk space | `mx clean --dry` to show, then ask the user; `mx clean -y` cleans all (system generations need sudo) |

Profiles: `mx list` shows them; use an existing one that fits. `-p <new>` creates one
(in a terminal manax asks first).

## Output

Results are tables. After a build manax prints one row per app that changed (size,
dependencies) and disk use before → after. Errors start with `error:`; a failed build
prints nix's error and leaves the config as it was ("nothing changed").

## More

- Every command and option: [references/commands.md](references/commands.md)
  (generated from `mx --help`; `mx <command> --help` works too).
- Setting manax up on a machine or a new host: [references/setup.md](references/setup.md).
