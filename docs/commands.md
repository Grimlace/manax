# mx command reference

Generated from `mx --help`; `manax` is the same program.

## `mx`

```
Manage NixOS apps by profile.

Every change edits your nixos-config (packages/catalog.toml and hosts/<host>/packages.toml),
rebuilds the system, and commits on success. If the rebuild fails, the files are put back as they
were.

Usage: mx [OPTIONS] <COMMAND>

Commands:
  list         List profiles and their apps, or one profile in detail [alias: ls]
  add          Add an app to the catalog and install it (also: adopt an unprofiled app) [alias:
               adopt]
  install      Install apps already in the catalog [alias: i]
  uninstall    Uninstall apps but keep them in the catalog (to install again later) [alias: un]
  remove       Uninstall and delete from the catalog. Also removes anything `mx list` shows that
               manax didn't install: AppImages, flatpaks and `nix profile` installs made by hand
               [alias: rm]
  flake        Apps from flakes, GitHub repos or .nix files you wrote
  flatpak      Flatpaks by short name (`sober` = org.vinegarhq.Sober) [alias: fk]
  appimage     AppImages in ~/AppImages (downloads are moved there and added to the app launcher)
               [alias: ap]
  mv           Move an app to another profile (`none` = no profile); never changes what's installed
  enable       Turn profiles on: installs their apps (except ones you removed)
  disable      Turn profiles off: uninstalls their apps
  profile      Create or delete profiles
  info         Details about one app
  set          Options of a NixOS-option app (a module, programs.*, services.*): list them, show
               one, or set one. The option is relative to the app (`systemd.enable`) or a full path.
               Values are TOML: true, 3, "text", ["a", "b"] (anything else is taken as text)
  disk         Where the disk space goes: disks, the biggest folders, and what the Nix store holds
               [alias: du]
  clean        Free disk space: old generations (keeping the newest), old profiles, Nix garbage.
               Shows what each step frees and asks first [alias: gc]
  search       Search nixpkgs (the same revision your system uses) [alias: s]
  try          Open a shell with apps without installing them
  ignore       Hide things from the no-profile list (or show them again with --undo)
  rebuild      Rebuild the system from the config [alias: r]
  update       Update flake inputs (all, or the ones named) and rebuild [alias: up]
  undo         Revert the last manax change and rebuild
  completions  Print shell completions
  skill        The agent skill (SKILL.md) that teaches coding agents to use manax
  help         Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## `mx list`

```
List profiles and their apps, or one profile in detail

Usage: mx list [OPTIONS] [PROFILE]

Arguments:
  [PROFILE]
          Profile to show in full (`none` = apps without a profile)

Options:
  -i, --installed
          Only installed apps

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx add`

```
Add an app to the catalog and install it (also: adopt an unprofiled app)

Usage: mx add [OPTIONS] <APP>

Arguments:
  <APP>
          App name (for nixpkgs apps: the attribute, e.g. `obs-studio`)

Options:
  -p, --profile <PROFILE>
          Profile to put it in (a new name is created; in a terminal manax asks first). Left out:
          asked

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --attr <ATTR>
          nixpkgs attribute when it differs from the name, e.g. `wineWow64Packages.staging`

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

      --flake <URL>
          From a flake: adds it to flake.nix inputs (e.g. github:owner/repo)

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

      --input <NAME>
          From a flake input already in flake.nix

      --package <ATTR>
          Package of the flake [default: default]

      --flatpak <ID>
          Flatpak app id, e.g. org.vinegarhq.Sober

      --appimage <URL>
          AppImage download URL

      --version <VERSION>
          AppImage version label

      --system
          Install system-wide instead of in the app profile (for apps other services start via
          D-Bus)

      --nixos <OPTION>
          A NixOS option to enable instead of a package, e.g. programs.steam.enable (repeatable)

      --custom
          Package built by packages/custom/<app>.nix

  -h, --help
          Print help
```

## `mx install`

```
Install apps already in the catalog

Usage: mx install [OPTIONS] <APPS>...

Arguments:
  <APPS>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx uninstall`

```
Uninstall apps but keep them in the catalog (to install again later)

Usage: mx uninstall [OPTIONS] <APPS>...

Arguments:
  <APPS>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx remove`

```
Uninstall and delete from the catalog. Also removes anything `mx list` shows that manax didn't
install: AppImages, flatpaks and `nix profile` installs made by hand

Usage: mx remove [OPTIONS] <APPS>...

Arguments:
  <APPS>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flake`

```
Apps from flakes, GitHub repos or .nix files you wrote

Usage: mx flake [OPTIONS] <COMMAND>

Commands:
  add   Add an app from: a flake URL (github:owner/repo, https://github.com/owner/repo, ...), a
        GitHub repo without a flake (uses nixpkgs or its AppImage release, or writes a starter
        file), a .nix file you wrote, or a directory with a flake.nix. Local files are copied into
        nixos-config
  show  What a flake offers, without adding anything
  list  Flake inputs in nixos-config and which apps use them [alias: ls]
  help  Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flake add`

```
Add an app from: a flake URL (github:owner/repo, https://github.com/owner/repo, ...), a GitHub repo
without a flake (uses nixpkgs or its AppImage release, or writes a starter file), a .nix file you
wrote, or a directory with a flake.nix. Local files are copied into nixos-config

Usage: mx flake add [OPTIONS] <THING>

Arguments:
  <THING>
          

Options:
  -p, --profile <PROFILE>
          

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

      --name <NAME>
          App name [default: from the package]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

      --package <ATTR>
          Package(s) of the flake to add, instead of being asked (repeatable)

      --module [<NAME>]
          Add one of its NixOS modules (nixosModules.<NAME>) instead of a package: imported, its
          `enable` option turned on, other options set with `mx set`

  -y, --yes
          Answer yes to its questions (use nixpkgs / the AppImage release when there's no flake)

  -h, --help
          Print help
```

## `mx flake show`

```
What a flake offers, without adding anything

Usage: mx flake show [OPTIONS] <THING>

Arguments:
  <THING>
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flake list`

```
Flake inputs in nixos-config and which apps use them

Usage: mx flake list [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flatpak`

```
Flatpaks by short name (`sober` = org.vinegarhq.Sober)

Usage: mx flatpak [OPTIONS] <COMMAND>

Commands:
  search  Search Flathub [alias: s]
  add     Add by short name or full id; asks when several apps share the name
  list    Flatpaks in the catalog and installed by hand [alias: ls]
  remove  Uninstall (from the catalog, or a flatpak installed by hand) [aliases: rm, uninstall]
  help    Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flatpak search`

```
Search Flathub

Usage: mx flatpak search [OPTIONS] <QUERY>...

Arguments:
  <QUERY>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flatpak add`

```
Add by short name or full id; asks when several apps share the name

Usage: mx flatpak add [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -p, --profile <PROFILE>
          

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flatpak list`

```
Flatpaks in the catalog and installed by hand

Usage: mx flatpak list [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx flatpak remove`

```
Uninstall (from the catalog, or a flatpak installed by hand)

Usage: mx flatpak remove [OPTIONS] <NAMES>...

Arguments:
  <NAMES>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx appimage`

```
AppImages in ~/AppImages (downloads are moved there and added to the app launcher)

Usage: mx appimage [OPTIONS] <COMMAND>

Commands:
  list    AppImages in ~/AppImages [alias: ls]
  sync    Move AppImage downloads to ~/AppImages and update launcher entries (the watcher runs this)
  keep    Declare one in the config with a source (downloaded again on a fresh install), then drop
          the loose file. A GitHub repo source follows its releases on `mx update` [alias: declare]
  remove  Delete AppImages and their launcher entries [alias: rm]
  help    Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx appimage list`

```
AppImages in ~/AppImages

Usage: mx appimage list [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx appimage sync`

```
Move AppImage downloads to ~/AppImages and update launcher entries (the watcher runs this)

Usage: mx appimage sync [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx appimage keep`

```
Declare one in the config with a source (downloaded again on a fresh install), then drop the loose
file. A GitHub repo source follows its releases on `mx update`

Usage: mx appimage keep [OPTIONS] <NAME> [SOURCE]

Arguments:
  <NAME>
          An AppImage in ~/AppImages (see mx ap ls), or a new app name

  [SOURCE]
          owner/repo or a GitHub URL (follows releases), or a download URL (pinned). Left out: read
          from the AppImage's update info, or looked up on GitHub, else asked

Options:
  -p, --profile <PROFILE>
          

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx appimage remove`

```
Delete AppImages and their launcher entries

Usage: mx appimage remove [OPTIONS] <NAMES>...

Arguments:
  <NAMES>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx mv`

```
Move an app to another profile (`none` = no profile); never changes what's installed

Usage: mx mv [OPTIONS] <APP> <PROFILE>

Arguments:
  <APP>
          

  <PROFILE>
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx enable`

```
Turn profiles on: installs their apps (except ones you removed)

Usage: mx enable [OPTIONS] <PROFILES>...

Arguments:
  <PROFILES>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx disable`

```
Turn profiles off: uninstalls their apps

Usage: mx disable [OPTIONS] <PROFILES>...

Arguments:
  <PROFILES>...
          

Options:
      --keep <APP,..>
          Apps of these profiles to keep installed

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx profile`

```
Create or delete profiles

Usage: mx profile [OPTIONS] <COMMAND>

Commands:
  add   Create a profile
  rm    Delete a profile; its apps stay in the catalog without a profile
  help  Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx profile add`

```
Create a profile

Usage: mx profile add [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -d, --description <DESCRIPTION>
          

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx profile rm`

```
Delete a profile; its apps stay in the catalog without a profile

Usage: mx profile rm [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx info`

```
Details about one app

Usage: mx info [OPTIONS] <APP>

Arguments:
  <APP>
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx set`

```
Options of a NixOS-option app (a module, programs.*, services.*): list them, show one, or set one.
The option is relative to the app (`systemd.enable`) or a full path. Values are TOML: true, 3,
"text", ["a", "b"] (anything else is taken as text)

Usage: mx set [OPTIONS] <APP> [OPTION] [VALUE]

Arguments:
  <APP>
          

  [OPTION]
          

  [VALUE]
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --unset
          Stop setting it (back to the default)

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx disk`

```
Where the disk space goes: disks, the biggest folders, and what the Nix store holds

Usage: mx disk [OPTIONS] [DIR]

Arguments:
  [DIR]
          Show this folder instead of every disk

Options:
  -l, --largest
          Like dust: the biggest folders anywhere, however deep, instead of level by level

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

  -d, --depth <DEPTH>
          Levels to show below each mount or the folder [default: 3]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

      --top <TOP>
          Entries per folder [default: 6]; with --largest, lines in all [default: a screenful]

  -h, --help
          Print help
```

## `mx clean`

```
Free disk space: old generations (keeping the newest), old profiles, Nix garbage. Shows what each
step frees and asks first

Usage: mx clean [OPTIONS]

Options:
  -k, --keep <KEEP>
          Generations to keep per profile, newest first (the current one always stays)
          
          [default: 3]

      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

      --keep-since <KEEP_SINCE>
          Also keep generations younger than this (7d, 12h, 2w; 0 = no time window)
          
          [default: 7d]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

      --roots
          Also remove `result` links and direnv shells in your home that pin old builds

      --optimise
          Afterwards, deduplicate identical store files (nix-store --optimise; slow)

      --dry
          Only show what would be freed

  -y, --yes
          Clean all of it without asking (needed without a terminal)

  -h, --help
          Print help
```

## `mx search`

```
Search nixpkgs (the same revision your system uses)

Usage: mx search [OPTIONS] <QUERY>...

Arguments:
  <QUERY>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx try`

```
Open a shell with apps without installing them

Usage: mx try [OPTIONS] <APPS>...

Arguments:
  <APPS>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx ignore`

```
Hide things from the no-profile list (or show them again with --undo)

Usage: mx ignore [OPTIONS] <NAMES>...

Arguments:
  <NAMES>...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --undo
          

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx rebuild`

```
Rebuild the system from the config

Usage: mx rebuild [OPTIONS] [MODE]

Arguments:
  [MODE]
          Possible values:
          - switch: Build and activate now, and boot into it
          - boot:   Activate on next boot
          - test:   Activate now, but don't boot into it
          - build:  Only build (no sudo), to check it works
          - apps:   Only the app profile: fast, no sudo (apps that need NixOS are left as they are)
          
          [default: switch]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help (see a summary with '-h')
```

## `mx update`

```
Update flake inputs (all, or the ones named) and rebuild

Usage: mx update [OPTIONS] [INPUTS]...

Arguments:
  [INPUTS]...
          

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx undo`

```
Revert the last manax change and rebuild

Usage: mx undo [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx completions`

```
Print shell completions

Usage: mx completions [OPTIONS] <SHELL>

Arguments:
  <SHELL>
          [possible values: bash, fish, zsh, nushell]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx skill`

```
The agent skill (SKILL.md) that teaches coding agents to use manax

Usage: mx skill [OPTIONS] <COMMAND>

Commands:
  install    Link the skill into every agent's skills folder found (~/.agents/skills, plus
             ~/.claude, ~/.codex, ~/.gemini, ~/.config/opencode, ~/.copilot when they exist)
  uninstall  Remove those links
  status     Where the skill is, and where it's linked [alias: ls]
  help       Print this message or the help of the given subcommand(s)

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx skill install`

```
Link the skill into every agent's skills folder found (~/.agents/skills, plus ~/.claude, ~/.codex,
~/.gemini, ~/.config/opencode, ~/.copilot when they exist)

Usage: mx skill install [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx skill uninstall`

```
Remove those links

Usage: mx skill uninstall [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

## `mx skill status`

```
Where the skill is, and where it's linked

Usage: mx skill status [OPTIONS]

Options:
      --repo <DIR>
          nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
          
          [env: MANAX_REPO=]

      --host <NAME>
          Host in hosts/<name> [default: this machine's hostname]
          
          [env: MANAX_HOST=]

  -n, --no-apply
          Only edit the config; apply later with `mx rebuild`

  -h, --help
          Print help
```

