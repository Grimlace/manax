# manax documentation

manax (*MAnage NIX*, command `mx`) manages the apps on a NixOS machine through your
nixos-config git repo. Each command edits two TOML files, builds, applies the result and
commits it. You get the feel of a package manager, and the config stays declarative.

The [README](../README.md) is the short version. These pages go deeper.

## For users

| Page | What's in it |
|---|---|
| [Getting started](getting-started.md) | Wiring manax into a flake, the first rebuild, adding a second machine |
| [Concepts](concepts.md) | Catalog, profiles, hosts, the two places apps go, commits and undo |
| [Sources](sources.md) | Every place an app can come from: nixpkgs, flakes, your own `.nix` files, Flathub, AppImages, NixOS options |
| [AppImages](appimages.md) | The download watcher, launcher entries, and making AppImages declarative with a source that follows releases |
| [File format](file-format.md) | Every key in `catalog.toml` and `hosts/<host>/packages.toml` |
| [Prompts and scripting](prompts-and-scripting.md) | When manax asks, what happens without a terminal, `-n`, coding agents |
| [Disk space](disk.md) | `mx disk`: disks, the biggest folders (level by level, or like dust), what the Nix store holds; `mx clean`: free old generations and garbage, with sizes first |
| [Removing manax](removing-manax.md) | `mx remove manax`: keep your apps as a plain NixOS module, or remove them too |
| [Troubleshooting](troubleshooting.md) | Apps not on PATH, sudo, failed builds, flatpak errors |
| [Command reference](commands.md) | Every command and option (generated from `--help`) |

## For contributors

| Page | What's in it |
|---|---|
| [Architecture](architecture.md) | How the Rust CLI and the Nix side fit together, what a change goes through, module by module |
| [Development](development.md) | Building, testing against a copy of a config, trying unpushed changes, regenerating docs |
