# Prompts and scripting

## When manax asks

manax doesn't guess when there's a real choice. In a terminal it asks:

| Situation | Question | Default |
|---|---|---|
| A name matches several things (flatpaks, flake packages) | numbered list: several numbers, `a` = all, Enter = cancel | cancel |
| A new app without `-p` | which profile, or "(none)" | — |
| `-p` names a profile that doesn't exist | create it? | yes |
| A repo has no flake, but nixpkgs has a package of that name | use it? | yes |
| A repo has no flake, but its latest release has an AppImage | use it? | yes |
| A release has several AppImages for this machine | which one | — |
| Nothing else was found for a repo | write a starter package? | **no** |
| `mx ap keep` found a source | use it? | yes |
| `mx ap keep` found no source | type one in (`owner/repo` or a URL) | cancel |
| You remove the last app that uses a flake input | drop the input too? | **no** |
| Deleting a loose binary in `~/.local/bin` | delete it? | **no** |
| `mx remove manax` | keep the apps, or remove them too, then confirm the plan | **no** |

You never pass a number as a command argument. Choices are made at the prompt.

## Without a terminal

When stdin isn't a terminal (scripts, CI, coding agents), manax never waits for input:

| Situation | What happens |
|---|---|
| ambiguous name | prints the numbered table and fails; rerun with the exact name (full flatpak id, `--package <attr>`) |
| no `-p` for a new app | the app gets no profile |
| `-p` with a new profile name | the profile is created |
| nixpkgs/AppImage fallback for a repo without a flake | not taken, unless you pass `--yes` |
| starter package | not written, unless you pass `--yes` |
| unused flake input | stays |
| `mx ap keep` found a source | used (it matched that exact file) |
| `mx ap keep` found nothing | fails; pass a source |
| deleting loose files | refused |
| `mx remove manax` | refused; it must run in a terminal |

## `-n`: edit without applying

`mx -n <command>` edits and stages the config but builds nothing. That's useful:

- for batching several changes into one rebuild (`mx rebuild` afterwards);
- where sudo isn't available. System changes need sudo to activate, and a script or an
  agent can't answer the prompt.

App-profile changes never need sudo.

## Output

- Results are tables.
- Errors start with `error:`. When a build fails, nix's own error is printed, and the
  output ends with "nothing changed" when files were put back.
- Colors are off when stdout isn't a terminal or `NO_COLOR` is set.
- The progress box only appears on a terminal (stderr). Otherwise nix runs plainly.

## Coding agents

`skill/manax/` is an [Agent Skills](https://agentskills.io) skill. It's a `SKILL.md`
that tells an agent what manax is, which command fits which request, and the rules
above (pass `-p`, use exact names, `-n` for system changes, ask the user before
destructive commands). The package adds `references/commands.md`, generated from
`--help`, and `references/setup.md`.

```sh
mx skill install     # symlink into ~/.agents/skills, plus ~/.claude/skills,
                     # ~/.codex/skills, ~/.gemini/skills, ~/.copilot/skills if those exist
mx skill status
mx skill uninstall
```

The links point into `/run/current-system/sw/share/manax/skills/manax`, so they follow
manax updates.
