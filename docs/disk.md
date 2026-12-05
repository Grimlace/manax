# Disk space

Two commands:

- `mx disk` (alias `du`) shows where the space goes, in about three seconds. It only
  reads.
- `mx clean` (alias `gc`) frees space from Nix: old generations, old profiles and
  garbage. It shows what each step frees before doing anything.

## `mx disk`

```
 nvme0n1p2  btrfs · 511 GB  /nix  /var  /home
 ███▉··················································  33 GB used (7%)  ·  476 GB free

 ├─ /nix
 │  └─ store                                   30 GB  ███████████▏········   56%  sizes from Nix (uncompressed)
 │     ├─ this system                          10 GB  ███▊················   19%  the running NixOS, without your apps
 │     ├─ your apps                           9.0 GB  ███▍················   17%  what only your apps need
 │     ├─ garbage                             7.2 GB  ██▋·················   13%  nothing uses it: mx clean
 │     └─ older generations, other roots      3.8 GB  █▍··················    7%
 │        ├─ older system generations (11)    174 MB  ▏···················   <1%  mx clean
 │        └─ shared: app profile generations + old pkg profile   2.7 GB      freed once all of them are gone
 ├─ /home/grim                                 24 GB  ████████▉···········   44%
 │  ├─ .local/share                            16 GB  ██████··············   30%
 │  │  ├─ Steam                                13 GB  ████▉···············   25%
 ...
```

**Disks.** Every real filesystem gets a line with its size, used and free space, and
where it's mounted. Bind mounts and the read-only `/nix/store` mount are counted once.

**The tree, level by level (default).** Each mount point, then its biggest folders,
three levels down (`-d` to change it).

- **What's shown:** a folder appears when it takes at least 1% of the disk's used space
  (and at least 64 MB). At most six per folder (`--top`); the rest are summed in
  "N more".
- **Merged chains:** a folder that is almost entirely one subfolder is shown as one row
  (`.local/share`).

**`-l`, the biggest folders anywhere (like [dust](https://github.com/bootandy/dust)).**
`mx disk -l` measures every level and shows the N biggest entries, however deep, still
as a tree. N is about a screenful by default; set it with `--top`. That leads
straight to what fills the disk:

```
 └─ /home/grim                                          24 GB  ████████▉···········   44%
    ├─ .local/share                                     16 GB  ██████··············   30%
    │  └─ Steam                                         13 GB  ████▉···············   25%
    │     └─ steamapps/common                          9.9 GB  ███▋················   18%
    │        └─ Hollow Knight Silksong/…               8.1 GB  ███·················   15%
    └─ restore/arch-backup-2026-12-03                  2.9 GB  █▏··················    5%
```

**Both layouts:**

- **`≥`:** some folders couldn't be read, so the size is a lower bound. `sudo mx disk`
  measures everything and still uses your home and app profile.
- **Percentages** are of everything listed. On a compressed filesystem (btrfs
  `compress=zstd`), folders add up to more than the disk's used space, and manax says
  so.

**One folder:** `mx disk ~/Games`, `mx disk ~/Games -l`, `mx disk ~/Games -d 2 --top 5`.

### How the Nix store is split

manax never walks `/nix/store`. It reads Nix's database (`nix path-info --all`: each
path's size and references) and the GC roots (`nix-store --gc --print-roots`), then
puts every path in one place:

| Part | What it is |
|---|---|
| this system | what the running NixOS needs without your apps |
| your apps | what only the apps in the catalog need (both the app profile and system apps) |
| older generations, other roots | paths alive only because of something other than the running system, grouped by what holds them |
| garbage | paths nothing refers to |

The older roots are grouped: system generations, app profile generations, the old
`pkg` profile, `result` links, direnv shells, running programs, other profiles. Space
that several groups hold together is listed as "shared: a + b". It's freed only when
all of them are gone.

Sizes are uncompressed NAR sizes: files deduplicated by `nix-store --optimise` count
each time.

## `mx clean`

```
❯ mx clean
╭───┬────────────────────────────────┬────────┬───────────────────────────────────────────────╮
│ # ┆ what                           ┆ frees  ┆ details                                       │
╞═══╪════════════════════════════════╪════════╪═══════════════════════════════════════════════╡
│ 1 ┆ system: 8 old generations      ┆ 174 MB ┆ keeps 4 (current, newest 3, younger than 7d); │
│   ┆                                ┆        ┆ deletes ones between #1 and #8 · sudo         │
│ 2 ┆ old pkg profile                ┆ 3.4 MB ┆ manax's profile from before the rename        │
│   ┆ garbage                        ┆ 7.2 GB ┆ already unused; always collected              │
╰───┴────────────────────────────────┴────────┴───────────────────────────────────────────────╯
 all together: 7.4 GB  (includes 2.7 GB that only goes once several of these are gone)
clean which? (garbage is always collected) [numbers (e.g. 1 3), a = all, Enter = cancel]
```

### What it considers

| Item | Kept | Done with |
|---|---|---|
| system generations | the current one, the newest `--keep` (3), any younger than `--keep-since` (7d), the one you booted | `sudo nix-env --profile /nix/var/nix/profiles/system --delete-generations …`, then `switch-to-configuration boot` so the boot menu drops them |
| your profiles (`~/.local/state/nix/profiles`: the app profile, `nix profile`, home-manager …) | the same rule | `nix-env --profile … --delete-generations …` (no sudo) |
| the old `pkg` profile | — (skipped while your session still uses it) | deleting its links |
| `result` links and direnv shells in your home (`--roots`) | those younger than `--keep-since` | deleting the links |
| garbage | — | `nix-store --gc`, always last |

Without `--roots`, manax still tells you how much those links pin.

### Sizes

"frees" is what removing that one item frees by itself. The total also counts space
that several items hold together (for example, a library that both an old system
generation and the old `pkg` profile use). manax computes this from the store's
reference graph, the same way `mx disk` does.

### Options

| Option | |
|---|---|
| `-k, --keep N` | generations to keep per profile [default: 3] |
| `--keep-since 7d` | also keep generations younger than this (`12h`, `2w`, `0` = no window) |
| `--roots` | also remove old `result` links and direnv shells |
| `--optimise` | then deduplicate identical store files (`nix-store --optimise`, slow) |
| `--dry` (or `-n`) | only show the plan |
| `-y, --yes` | everything, without asking (needed without a terminal) |

At the end, manax prints how much more free space the disk has.

### Compared with `nix-collect-garbage` and `nh clean`

- **`nix-collect-garbage -d`** deletes every old generation of every profile you own,
  then collects garbage. It can't keep "the last few". `--delete-older-than 14d` keeps
  by age only.
- **`nh clean`** is the "smart" one this follows. It keeps the newest `--keep` and
  anything younger than `--keep-since` in every profile, removes `result`/direnv GC
  roots, and runs the garbage collector, showing a plan first. Its defaults are more
  aggressive (keep 1, no time window).
- **`mx clean`** uses the same keep rules (defaults keep 3 / 7 days) and adds the size
  of every step, computed before anything is deleted. It also knows manax's own
  leftovers (the `pkg` profile) and updates the boot menu after deleting system
  generations.
