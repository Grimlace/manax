# AppImages

manax handles AppImages in two ways:

| | Loose | Declared |
|---|---|---|
| Lives in | `~/AppImages` | the Nix store, in the app profile |
| Comes from | a download | the catalog (`source = "appimage"`) |
| On a fresh install | gone | downloaded again |
| Updates | download a newer file | `mx update` (when the source is a GitHub repo) |
| Listed under | `appimages` in `mx list` | its profile |

## Loose AppImages: the download watcher

The NixOS module adds a systemd user path unit, `manax-appimages.path`. It watches
`~/Downloads` and `~/AppImages`; nothing polls. When something changes there, it runs
`manax appimage sync --quiet`, which:

1. **Moves finished downloads** ending in `.AppImage` from `~/Downloads` to
   `~/AppImages`. A file counts as finished when it is an ELF executable and there's no
   `.part`, `.crdownload` or `.download` file next to it.
2. **Makes it executable** and creates a launcher entry
   (`~/.local/share/applications/manax-ap-<name>.desktop`) with the app's own name and
   icon. Both are read from inside the AppImage with `unsquashfs`. App launchers, the
   dux shell and anything else that reads desktop entries find it.
3. **Replaces older copies.** A newer download of the same app replaces the older one.
4. **Cleans up.** Entries whose file is gone are removed.
5. **Keeps helper commands working.** Some apps install commands in `~/.local/bin` that
   point at the AppImage, like T3 Code's `t3`. They are repointed to the new location.

The service also runs once at login, for anything that arrived in the meantime.

```sh
mx ap ls                  # what's in ~/AppImages, with version, size and helper commands
mx ap sync                # run the sync by hand
mx ap rm some-app         # delete the file, its entry, icon and helper commands
```

## Declaring an AppImage with a source

`mx ap keep <app> [source] [-p profile]` (alias `declare`) puts an AppImage into the
catalog. A fresh install then downloads it again. Once it is applied, the loose copy is
deleted (with `-n`, the loose copy stays).

The source decides what happens later:

| Source | Example | What manax stores | `mx update` |
|---|---|---|---|
| GitHub repo | `owner/repo`, `github:owner/repo`, `https://github.com/owner/repo` | latest release file: `url` + `hash` + `version`, plus `repo` and `asset` | moves to newer releases |
| GitHub release link | `https://github.com/o/r/releases/download/v1.2/App-1.2-x86_64.AppImage` | the same as a repo; the file name becomes the `asset` pattern | moves to newer releases |
| Other URL | `https://example.com/app.AppImage` | `url` + `hash` (pinned) | nothing to follow |

### Leaving the source out

`mx ap keep t3-code -p desktop` works out the source by itself:

1. **Update info inside the AppImage.** Many AppImages carry a `.upd_info` ELF section
   saying where updates come from, such as `gh-releases-zsync|owner|repo|latest|App-*x86_64.AppImage.zsync`.
   manax reads it.
2. **GitHub search.** Otherwise manax searches GitHub for the app's name and checks
   whether a repo's latest release has this same file. A match on the file name is
   strong evidence, so it's offered as the source.
3. **Ask.** If nothing is found, manax asks you in a terminal. Without a terminal it
   stops and tells you to pass a source.

In a terminal you confirm what was found before anything is downloaded.

### `repo` and `asset`

```toml
[apps.t3-code]
source = "appimage"
url = "https://github.com/pingdotgg/t3code/releases/download/v0.1.13/T3-Code-x86_64.AppImage"
hash = "sha256-2sG76ek8Gl+wlCMyvvqZhZf2oIYjKod2bvXYI1pE9W0="
version = "0.1.13"
repo = "pingdotgg/t3code"
asset = "T3-Code-x86_64.AppImage"
```

- **`url`, `hash` and `version`** are what Nix builds from. They're pinned, so the
  config stays reproducible.
- **`repo` and `asset`** are only for `mx update`. `asset` is the release file name, with
  `*` where the version was (`App-*-x86_64.AppImage`), so manax picks the same file in
  later releases.
- **When the file name changes between releases** (some projects put a code name in it),
  manax falls back to the only x86_64 AppImage in the release. If there are several, it
  asks.

`mx update` checks every AppImage that follows a repo; `mx update <app>` checks one.
When a new release is out, `url`, `hash` and `version` change in one `manax:` commit.

### How a declared AppImage is built

`nix/resolve.nix` fetches the file with `fetchurl` and wraps it with
`appimageTools.wrapType2`. It also copies the AppImage's desktop entries (with `Exec`
rewritten) and icons into the package, so it appears in launchers like any other app.

## Running AppImages at all

The machine also needs:

```nix
programs.appimage = { enable = true; binfmt = true; };
```

With that, AppImages run directly (`./App.AppImage`) through `appimage-run`.
Without it, loose AppImages won't start on NixOS.
