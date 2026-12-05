# Removing manax

`mx remove manax` (or `mx uninstall manax`) takes manax out of your nixos-config. It
only runs in a terminal, because it asks what to do with the apps manax manages:

| Choice | Result |
|---|---|
| **keep them** | Each host gets `hosts/<host>/apps.nix`, a plain NixOS module with that host's apps. Your machine keeps everything, now as system packages. |
| **remove them too** | Every app manax installed is uninstalled along with manax. |

After that you see the plan and confirm it (default: no).

## What it does

1. **flake.nix.** Removes the blocks between `# manax:begin input|module|output` and
   `# manax:end ...`, the `# manax:inputs` line, and `manax` from the `outputs`
   arguments. If you kept the apps, the module block is replaced with
   `./hosts/${name}/apps.nix`, using the same host path the module block used.
2. **apps.nix** (keep only). Written per host:
   - nixpkgs apps as `pkgs.<attr>`;
   - flake apps as `inputs.<input>.packages.${system}.<package>`;
   - AppImages as `appimageTools.wrapType2` with the pinned `fetchurl`;
   - custom packages through a small `callCustom` helper;
   - NixOS options as `<option> = true;`;
   - flatpaks as `services.flatpak.packages`.
3. **TOML files.** Moves `packages/catalog.toml` and every `hosts/*/packages.toml` to
   `packages/manax.old/`. `packages/custom/` stays, since apps.nix uses it.
4. **Lock, rebuild, commit.** Runs `nix flake lock` (dropping the manax input), rebuilds
   and switches the system, then commits everything as one `manax:` commit.
5. **Cleanup outside the repo.** Deletes the app profile
   (`~/.local/state/nix/profiles/manax*`) and the agent skill links.

If anything fails before the commit, every file goes back as it was.

`-n` stops after step 3 plus the lock: the changes are staged, and you apply them with
`sudo nixos-rebuild switch --flake ~/nixos-config`, then commit.

## The markers are required

Without all three `manax:begin/end` pairs, `mx remove manax` refuses and says which ones
are missing. Add them around:

- the `manax` input,
- the `(manax.lib.module { ... })` entry in your modules list,
- the `manaxApps = ...;` output.

## Afterwards

- **Log out and back in.** The session still lists the old app profile on `PATH`.
- **AppImages in `~/AppImages` stay**, with their launcher entries. Nothing moves new
  downloads there anymore, because the watcher came from the manax module.
- **Coming back** is `git revert <that commit>` followed by
  `sudo nixos-rebuild switch --flake ~/nixos-config`.
