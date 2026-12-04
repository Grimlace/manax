//! The agent skill: skill/manax/SKILL.md (Agent Skills format, agentskills.io) teaches
//! coding agents what manax does and how to drive it. `mx skill install` links it into
//! every agent's user skills folder found on this machine.
use crate::cli::Cli;
use crate::ctx::home;
use crate::ui::{self, dim, green, note, warn};
use anyhow::{Result, bail};
use clap::CommandFactory;
use comfy_table::Cell;
use std::path::PathBuf;

/// Where the skill folder is: the system's copy (a stable path across updates), the
/// package this binary came from, or the source tree in development.
pub fn source() -> Option<PathBuf> {
    let stable = PathBuf::from("/run/current-system/sw/share/manax/skills/manax");
    let from_exe = std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::canonicalize(e).ok())
        .and_then(|e| Some(e.parent()?.parent()?.join("share/manax/skills/manax")));
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skill/manax");
    [Some(stable), from_exe, Some(dev)]
        .into_iter()
        .flatten()
        .find(|p| p.join("SKILL.md").exists())
}

/// User skills folders, and whether that agent seems to be used here.
/// ~/.agents/skills is the shared one (read by Codex, Cursor, OpenCode and others).
fn targets() -> Vec<(&'static str, PathBuf, bool)> {
    let h = home();
    [
        ("shared (~/.agents)", h.join(".agents/skills"), true),
        (
            "Claude Code",
            h.join(".claude/skills"),
            h.join(".claude").exists(),
        ),
        ("Codex", h.join(".codex/skills"), h.join(".codex").exists()),
        (
            "Gemini CLI",
            h.join(".gemini/skills"),
            h.join(".gemini").exists(),
        ),
        (
            "GitHub Copilot",
            h.join(".copilot/skills"),
            h.join(".copilot").exists(),
        ),
    ]
    .into_iter()
    .collect()
}

pub fn install() -> Result<()> {
    let Some(src) = source() else {
        bail!(
            "can't find the skill files (share/manax/skills/manax); is manax installed by the NixOS module?"
        )
    };
    for (agent, dir, used) in targets() {
        if !used {
            continue;
        }
        let link = dir.join("manax");
        if let Ok(old) = std::fs::read_link(&link) {
            if old == src {
                note(&format!("{agent}: already linked"));
                continue;
            }
            std::fs::remove_file(&link)?;
        } else if link.exists() {
            warn(&format!(
                "{agent}: {} exists and isn't manax's link; left alone",
                link.display()
            ));
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        std::os::unix::fs::symlink(&src, &link)?;
        println!("{} {agent}: {}", green("✓"), link.display());
    }
    note("agents load skills when they start: restart open agent sessions");
    Ok(())
}

pub fn uninstall() -> Result<()> {
    for (agent, dir, _) in targets() {
        let link = dir.join("manax");
        if std::fs::read_link(&link).is_ok() {
            std::fs::remove_file(&link)?;
            println!("{} {agent}: removed {}", green("✓"), link.display());
        }
    }
    Ok(())
}

pub fn status() -> Result<()> {
    match source() {
        Some(s) => println!(" skill: {}", s.display()),
        None => println!(" skill: not found"),
    }
    let mut t = ui::new_table(&["", "agent", "folder"]);
    for (agent, dir, used) in targets() {
        let link = dir.join("manax");
        let (mark, color) = if std::fs::read_link(&link).is_ok() {
            ("●", comfy_table::Color::Green)
        } else if used {
            ("✗", comfy_table::Color::Red)
        } else {
            ("·", comfy_table::Color::DarkGrey)
        };
        t.add_row(vec![
            Cell::new(mark).fg(color),
            Cell::new(agent),
            Cell::new(link.display()),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("● linked  ✗ not linked (mx skill install)  · agent not found here")
    );
    Ok(())
}

/// Every visible command's --help, as one markdown file (skill/manax/references/commands.md).
pub fn help_md() {
    let mut root = Cli::command().bin_name("mx");
    root.build();
    println!(
        "# mx command reference\n\nGenerated from `mx --help`; `manax` is the same program.\n"
    );
    fn walk(cmd: &mut clap::Command, path: &str) {
        let name = if path.is_empty() {
            "mx".to_string()
        } else {
            format!("mx {path}")
        };
        println!(
            "## `{name}`\n\n```\n{}\n```\n",
            cmd.render_long_help().to_string().trim_end()
        );
        let subs: Vec<String> = cmd
            .get_subcommands()
            .filter(|s| !s.is_hide_set() && s.get_name() != "help")
            .map(|s| s.get_name().to_string())
            .collect();
        for s in subs {
            let sub_path = if path.is_empty() {
                s.clone()
            } else {
                format!("{path} {s}")
            };
            if let Some(c) = cmd.find_subcommand_mut(&s) {
                walk(c, &sub_path);
            }
        }
    }
    walk(&mut root, "");
}
