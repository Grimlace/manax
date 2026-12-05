# Troubleshooting

## An app installed but isn't on PATH or in the launcher

The app profile reaches `PATH` and `XDG_DATA_DIRS` when you log in. A session started
before the first manax rebuild doesn't have it. manax warns: "this session doesn't use
the app profile yet". **Log out and back in once.**

Until then, run the app by path, `~/.local/state/nix/profiles/manax/bin/<cmd>`, or use
`mx try <app>`.

If you used manax when it was still called `pkg`, the session may still list the old
profile. After re-login, delete it: `rm ~/.local/state/nix/profiles/pkg*`.

## "nothing changed: the config files were put back"

The build or the activation failed, so manax restored the files. The nix error is
printed above that line. Common causes:

- **"'x' isn't in nixpkgs":** the attribute name is wrong. Try `mx search <words>`, or
  `--attr` when the attribute differs from the name.
- **A flake input changed its outputs:** `mx flake show <input>` lists what it offers
  now.
- **A hash mismatch for an AppImage:** the file at the URL changed. Run
  `mx update <app>` if it follows a repo. Otherwise run `mx ap keep <app> <url>` again.

## A new file isn't seen by the build

Flakes only see files that git tracks. manax `git add`s what it writes. After adding
files by hand, run `git add` before `mx rebuild`.

## sudo

Only system changes need sudo, and only for activation: building runs as you. Where
sudo can't be answered (agents, scripts), use `mx -n <command>` and then run
`mx rebuild` yourself.

## Flatpaks: the switch seems stuck, or fails offline

nix-flatpak installs flatpaks with a systemd service that runs during the switch. Out of
the box it is a oneshot, so the switch waits, silently, until every flatpak and runtime
is downloaded (it can look stuck at "restarting sysinit-reactivation.target"). The
manax module makes it a normal service, so the switch finishes right away, and `mx`
then shows the installer in its own box: what it is installing, how much it downloaded
and how fast. Stopping `mx` there (Ctrl-C) doesn't stop the install; follow it with
`journalctl -fu flatpak-managed-install`.

The installer fails when Flathub is unreachable. The manax module disables it when no
flatpaks are declared. With flatpaks declared, switch again once you're online.

## An AppImage download wasn't picked up

- Check that the watcher runs: `systemctl --user status manax-appimages.path`.
- The file must end in `.AppImage` (any case) and be complete. A `.part` or
  `.crdownload` file next to it means it's still downloading.
- Run `mx ap sync` to do it by hand.
- AppImages need `programs.appimage = { enable = true; binfmt = true; };` to start at all.

## `mx rebuild` doesn't use my local manax changes

nixos-config gets manax from its flake input (GitHub), not from your checkout. See
[Development](development.md#trying-changes-in-your-nixos-config).

## `mx undo` refuses

It won't revert over uncommitted edits to the files that commit touched. Commit or
discard them first.
