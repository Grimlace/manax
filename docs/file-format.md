# File format

Both files are TOML. manax edits them in place and keeps comments and ordering.

## `packages/catalog.toml`

```toml
[profiles.desktop]
description = "Everyday GUI apps"
apps = ["firefox", "kitty", "helium", "t3-code"]

[profiles.gaming]
description = "Games and launchers"
apps = ["steam", "sober", "wine"]

[apps.helium]
source = "flake"
input = "helium"
```

### `[profiles.<name>]`

| Key | Type | Meaning |
|---|---|---|
| `description` | string | shown in `mx list` |
| `apps` | array of strings | the apps in this profile. An app belongs to at most one profile |

### `[apps.<name>]`

Only needed when an app isn't "the nixpkgs attribute named like the app". An app
without a profile also keeps an entry here, which is what keeps it in the catalog.

| Key | Sources | Meaning |
|---|---|---|
| `source` | all | `nixpkgs` (default), `flake`, `custom`, `appimage`, `flatpak`, `nixos` |
| `system` | all package sources | `true`: install system-wide instead of in the app profile |
| `attr` | nixpkgs | attribute path, e.g. `"wineWow64Packages.staging"` |
| `input` | flake, nixos | flake input name [default: the app name] |
| `package` | flake | `packages.<system>.<package>` [default: `"default"`] |
| `url` | appimage | download URL |
| `hash` | appimage | SRI hash of the file (`sha256-...`) |
| `version` | appimage | version label |
| `repo` | appimage | GitHub `owner/repo` whose releases `mx update` follows |
| `asset` | appimage | release file name, `*` for the version part |
| `id` | flatpak | app id, e.g. `"org.vinegarhq.Sober"` |
| `origin` | flatpak | remote [default: `"flathub"`] |
| `enable` | nixos | NixOS options set to `true`, e.g. `["programs.steam.enable"]` |
| `module` | nixos | a module to import: `<input>.nixosModules.<module>` (`input` defaults to the app name) |
| `settings` | nixos | a table of option path → value, e.g. `"programs.foo.bar" = true` (`mx set`) |
| `match` | nixos (any) | names that `mx list` recognizes the app by |

`source = "custom"` builds `packages/custom/<app>.nix` (see
[Sources](sources.md#your-own-nix-files-custom)).

## `hosts/<host>/packages.toml`

```toml
profiles = ["desktop", "dev", "gaming"]
removed = ["libreoffice"]
extra = ["obs-studio"]
ignore = ["xterm"]
```

| Key | Meaning |
|---|---|
| `profiles` | profiles that are on for this machine |
| `removed` | apps of those profiles that this machine does **not** install |
| `extra` | apps installed regardless of profiles (also apps without a profile) |
| `ignore` | names hidden from the "outside manax" part of `mx list` |

An app is installed when (its profile is in `profiles` and it isn't in `removed`), or
when it is in `extra`.

## Other files manax writes

| Path | Written by | What |
|---|---|---|
| `flake.nix` | `mx flake add`, `mx add --flake`, `mx remove` (unused input), `mx remove manax` | inputs below `# manax:inputs`; the manax blocks |
| `flake.lock` | the same, `mx update` | relocked after input changes |
| `packages/custom/<app>.nix` | `mx flake add ./file.nix`, starter files | your packages |
| `flakes/<name>/` | `mx flake add ./dir` | copied local flakes |
| `hosts/<host>/apps.nix` | `mx remove manax` (keep apps) | a plain NixOS module with the host's apps |
| `packages/manax.old/` | `mx remove manax` | the TOML files, kept for coming back |

Outside the repo:

| Path | What |
|---|---|
| `~/.config/manax/config.toml` | `repo = "..."` |
| `~/.local/state/nix/profiles/manax*` | the app profile and its generations |
| `~/AppImages/`, `~/.local/share/applications/manax-ap-*.desktop` | loose AppImages and their entries |
| `/etc/manax/state.json` | what the running system was built with |
