# Disk space

`mx disk` (alias `du`) shows where the space goes, in about three seconds:

```
 nvme0n1p2  btrfs · 511 GB  /nix  /var  /home
 ███▉··················································  33 GB used (7%)  ·  476 GB free

 ├─ /nix                                    30 GB  ███████████▏········   56%
 │  └─ store                                30 GB  ███████████▏········   56%  sizes from Nix (uncompressed)
 │     ├─ this system                       10 GB  ███▊················   19%  the running NixOS, without your apps
 │     ├─ your apps                        9.0 GB  ███▍················   17%  by profile below
 │     ├─ garbage                          7.2 GB  ██▋·················   13%  nothing uses it: nix-store --gc
 │     └─ older generations, other roots   3.8 GB  █▍··················    7%
 │        ├─ older system generations (10) 161 MB  ····················   <1%  sudo nix-collect-garbage --delete-older-than 14d
 │        └─ shared: app profile generations + old pkg profile   2.7 GB ...   freed once all of them are gone
 ├─ /home/grim                              24 GB  ████████▊···········   44%
 │  ├─ .local/share                         16 GB  ██████··············   30%
 │  │  ├─ Steam                             13 GB  ████▉···············   25%
 ...

 apps by profile  9.0 GB in the store for your apps
 │ gaming   ┆ 4 ┆ 2.9 GB ┆ ████████████████ ┆ prismlauncher 2.0 GB  wine 914 MB │
 │ office   ┆ 1 ┆ 1.8 GB ┆ █████████▉······ ┆ libreoffice 1.8 GB                │

 biggest apps
 │ prismlauncher ┆ gaming   ┆ 2.0 GB ┆ ████████████████ ┆ 3.3 GB │
 │ t3-code       ┆ AppImage ┆ 256 MB ┆ ██·············· ┆ —      │
```

## What each part means

**Disks.** Every real filesystem gets a line with its size, used and free space, and
where it's mounted. Bind mounts and the read-only `/nix/store` mount are counted once.

**The tree.** Each mount point, then its biggest folders, down to about four levels.

- **What's shown:** a folder appears when it takes at least 1% of the disk's used space
  (and at least 64 MB). At most six per level; the rest are summed in "N more".
- **Merged chains:** a folder that is almost entirely one subfolder is shown as one row
  (`.local/share`).
- **`≥`:** some folders couldn't be read, so the size is a lower bound. `sudo mx disk`
  measures everything and still uses your home, app profile and nixos-config.
- **Percentages** are of everything listed. On a compressed filesystem (btrfs
  `compress=zstd`), folders add up to more than the disk's used space, and manax says
  so.

**The Nix store.** manax never walks `/nix/store`. It reads Nix's database
(`nix path-info --all`: each path's size and references) and the GC roots
(`nix-store --gc --print-roots`), then sorts every path into one place:

| Part | What it is | How to free it |
|---|---|---|
| this system | what the running NixOS needs without your apps | — |
| your apps | what only the apps in the catalog need (both the app profile and system apps) | uninstall apps (table below) |
| older generations, other roots | paths alive only because of something other than the running system | the command shown next to each group |
| garbage | paths nothing refers to | `nix-store --gc` |

Older roots are grouped: system generations, app profile generations, the old `pkg`
profile, `result` links, direnv shells, running programs, other profiles. Space held
by several groups together is listed as "shared: a + b" and is freed only when all of
them are gone.

**Apps by profile.**

- **frees:** what turning the profile off (and collecting garbage) would free, meaning
  everything only that profile's apps need.
- **shared:** libraries that apps in several profiles need.

**Biggest apps.**

- **frees:** what uninstalling one app would free.
- **with everything it uses:** its full closure, including libraries shared with other
  apps and with the system.
- **Flatpaks and loose AppImages** are listed too, with their size on disk.

Store sizes are uncompressed NAR sizes: files deduplicated by `nix-store --optimise`
count each time.

## A single folder

```sh
mx disk ~/.local/share            # a tree of that folder
mx disk ~/Games -d 2 --top 5      # 2 levels, 5 entries per folder
```
