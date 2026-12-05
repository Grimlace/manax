# Development

## Building

```sh
nix develop            # or direnv (.envrc): cargo, rustc, clippy, rustfmt, rust-analyzer
cargo build
cargo test
cargo clippy --all-targets
cargo fmt
nix build              # the full package: wrapper, completions, skill
```

The binary is `target/debug/manax`. `mx` is only a symlink in the Nix package.

## Testing against a config without touching yours

Every command takes `--repo` and `-n`. A throwaway copy of a config is the safest place
to test:

```sh
cp -r ~/nixos-config /tmp/cfg
cd /tmp/cfg && git add -A && git commit -qm base
target/debug/manax --repo /tmp/cfg -n add cowsay -p shell
git -C /tmp/cfg diff --cached
nix build --no-link /tmp/cfg#manaxApps.$(hostname)    # does the result build?
```

To test prompts, give the command a terminal with `script`:

```sh
printf '2\ny\n' | script -qec "target/debug/manax --repo /tmp/cfg -n remove manax" /dev/null
```

For AppImage code, point `HOME` at a scratch directory with an `AppImages/` folder
(symlinks to real AppImages work).

## Trying changes in your nixos-config

nixos-config gets manax from its flake input, so `mx rebuild` builds the pushed
version. To build with your checkout instead:

```sh
nixos-rebuild build --flake ~/nixos-config --override-input manax ~/path/to/manax
nix build ~/nixos-config#manaxApps.$(hostname) --override-input manax ~/path/to/manax
```

After pushing, run `mx update manax` in nixos-config.

## Regenerating the command reference

`docs/commands.md` and the skill's `references/commands.md` both come from the clap
definitions in `src/cli.rs`. The package regenerates the skill copy at build time.
Regenerate the docs copy after changing commands or help text:

```sh
cargo run -q -- __help-md > docs/commands.md
```

## Conventions

- **Messages say what happened and what to do next.** Errors include the command that
  fixes them (`mx search <app>`, `mx ap keep <app> <owner/repo or URL>`).
- **Ask instead of assuming,** and only through `ui::pick`, `ui::confirm` or
  `ui::ask_line`. Decide and document what happens without a terminal (see
  [Prompts and scripting](prompts-and-scripting.md)).
- **Anything that changes the repo goes through a `Session`** (or keeps its own
  snapshot), so a failure restores it.
- **Commit messages that manax writes start with `manax:`.** `mx undo` depends on it.
- **The Nix side and the CLI must agree** on what "installed" means. Change both
  together.
