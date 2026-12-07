# Concepts

## Catalog and host

Two files in your repo hold everything manax knows:

| File | Scope | Holds |
|---|---|---|
| `packages/catalog.toml` | every machine | every app you know about, grouped in **profiles**, plus where apps come from when that isn't "the nixpkgs attribute of the same name" |
| `hosts/<host>/packages.toml` | one machine | which profiles are **on**, apps **removed** from them, **extra** apps installed on their own, names to **ignore** in `mx list` |

Being in the catalog doesn't mean installed. An app is installed on a machine when:

- its profile is on and the app isn't in `removed`, **or**
- the app is in `extra`.

This split is what makes `uninstall` and `remove` different:

| Command | Catalog | This machine |
|---|---|---|
| `mx uninstall gimp` | stays | uninstalled (added to `removed`, or taken out of `extra`) |
| `mx install gimp` | — | installed again |
| `mx remove gimp` | deleted | uninstalled |

Both files are fine to edit by hand. manax edits them with a format-preserving TOML
library, so your comments and layout survive. Run `mx rebuild` after hand edits. See
[File format](file-format.md) for every key.

## Profiles

A profile is a named group of apps with a description: `desktop`, `dev`, `gaming`,
and so on.

- **One profile per app.** `mx mv <app> <profile>` regroups an app; `mv` never installs
  or uninstalls anything.
- **On or off per machine.** `mx enable gaming` installs the whole group;
  `mx disable gaming` uninstalls it. `mx disable media --keep gimp` turns the profile
  off but keeps gimp, which moves to `extra`.
- **Apps without a profile** live under `mx list none`. They are installed only when
  they're in `extra`.

## Where apps end up

Apps go to one of two places. manax picks the right one, and only rebuilds what a change
touches.

| | App profile | System |
|---|---|---|
| Path | `~/.local/state/nix/profiles/manax` | `/nix/var/nix/profiles/system` |
| Holds | nixpkgs packages, flake packages, AppImages, custom packages | NixOS-option apps (`source = "nixos"`), flatpaks, apps marked `system = true` |
| Built from | flake output `manaxApps.<host>` | `nixosConfigurations.<host>` |
| A change takes | seconds, **no sudo** | a system rebuild; sudo only to activate |

Both are built from the same flake, the same lock file and the same nixpkgs. The app
profile is a `buildEnv` that holds every ordinary app. The NixOS module puts it on
`PATH` and in `XDG_DATA_DIRS` through `environment.profiles`, which is why new apps
appear after a re-login.

Use `system = true` (`mx add <app> --system`) for apps that other services must find,
for example over D-Bus.

`mx info <app>` shows where an app goes, in its "goes into" row.

## A change, start to finish

Every changing command runs the same steps:

1. **Edit** the TOML files (and flake.nix or `packages/custom/` when the command needs it).
2. **Stage** them with `git add`, because a flake only sees files git knows about.
3. **Build and apply.**
   - Only app-profile apps changed: just the app profile is built.
   - Otherwise: the app profile first, then the system.
   - A progress box shows every running download (with its own bar, total speed and
     time left) and build (a bar, estimated from its last build, and its latest log
     line) in place while nix runs; activation, flatpak installs and
     garbage collection get one too. Afterwards
     manax prints one row per app that changed (size, dependencies) and disk use
     before → after.
4. **Commit** the files with a message starting with `manax:`.

If the build or the activation fails, every touched file goes back to how it was, and
the app profile goes back to its previous generation. The output ends with
"nothing changed".

`-n` (`--no-apply`) stops after step 2. Apply later with `mx rebuild`.

## Pending changes

The NixOS module writes `/etc/manax/state.json`, and the app profile has
`share/manax/state.json`. Each records which apps it was built with. `mx list`
compares them to the config:

- `↑`: an app that installs on the next rebuild
- `↓`: an app that is removed on the next rebuild

## Undo and history

Every manax commit starts with `manax:`.

- `mx undo` reverts the most recent one and rebuilds. If the rebuild fails, the revert
  is aborted.
- Plain git works too: `git log --grep '^manax:'`, `git revert`, then `mx rebuild`.

## Things manax didn't install

`mx list` also scans for apps that no catalog entry accounts for. It shows them under
"outside manax" (`⚠`), and AppImages under `appimages` (`●`):

| Kind | Found in | `mx remove` does |
|---|---|---|
| system | GUI apps that other NixOS modules install | refuses, and points at the module that installs it |
| nix profile | `nix profile install` | `nix profile remove` |
| flatpak | flatpaks installed by hand | `flatpak uninstall` |
| appimage | `~/AppImages` | deletes the file, its launcher entry, icon and helper commands |
| `~/.local/bin`, `~/Applications` | loose binaries | deletes them, after asking |

`mx ignore <name>` hides something from the list. `mx add <name> -p <profile>` adopts
it into the catalog.

## manax itself

manax shows up as an app too:

- `mx list` ends with its version and the commit your flake locks.
- `mx info manax` shows details.
- `mx update manax` updates it.
- `mx remove manax` takes it out (see [Removing manax](removing-manax.md)).
