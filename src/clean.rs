//! `mx clean`: free disk space the safe way.
//!
//! Like `nh clean`, it keeps the newest generations of every profile (and any newer than
//! a time window) instead of deleting all of them. It also shows, before doing
//! anything, exactly how much each step frees. It knows the store's reference graph
//! (from `mx disk`), so "frees" means what really goes away, not just the size of the
//! deleted generation:
//!
//! - old generations of the system profile (sudo) and of your own profiles
//! - the old `pkg` profile from before the rename
//! - with `--roots`: old `result` links and direnv shells that pin builds
//! - then the garbage: `nix-store --gc`
use crate::ctx::home;
use crate::disk::{Store, gc_roots};
use crate::sys::{apps_profile, capture, human_size, run};
use crate::ui::{self, bold, dim, green, note, step, warn};
use anyhow::{Result, bail};
use comfy_table::{Cell, CellAlignment};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

pub struct Opts {
    pub keep: usize,
    pub keep_since: String,
    pub roots: bool,
    pub optimise: bool,
    pub dry: bool,
    pub yes: bool,
}

/// "7d", "12h", "2w", "30m", "0" -> a duration.
fn parse_duration(s: &str) -> Result<Duration> {
    let s = s.trim();
    if s == "0" {
        return Ok(Duration::ZERO);
    }
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: u64 = num
        .parse()
        .map_err(|_| anyhow::anyhow!("'{s}' isn't a duration (like 7d, 12h, 2w)"))?;
    let secs = match unit {
        "s" => 1,
        "m" => 60,
        "h" | "" => 3600,
        "d" => 86400,
        "w" => 7 * 86400,
        _ => bail!("'{s}' isn't a duration (like 7d, 12h, 2w)"),
    };
    Ok(Duration::from_secs(n * secs))
}

/// When a link was made (its own mtime, not its target's).
fn link_age(p: &Path) -> Option<Duration> {
    let m = std::fs::symlink_metadata(p).ok()?.modified().ok()?;
    SystemTime::now().duration_since(m).ok()
}

fn ago(d: Option<Duration>) -> String {
    let Some(d) = d else { return "?".into() };
    let h = d.as_secs() / 3600;
    match h {
        0 => "under an hour ago".into(),
        1..=47 => format!("{h} h ago"),
        _ => format!("{} days ago", h / 24),
    }
}

struct Generation {
    number: u64,
    link: PathBuf,
    age: Option<Duration>,
}

/// A profile's generations, oldest first, and the current one's number.
fn generations(profile: &Path) -> (Vec<Generation>, Option<u64>) {
    let Some(dir) = profile.parent() else {
        return (vec![], None);
    };
    let name = profile
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let number = |file: &str| -> Option<u64> {
        file.strip_prefix(&format!("{name}-"))?
            .strip_suffix("-link")?
            .parse()
            .ok()
    };
    let mut gens: Vec<Generation> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            Some(Generation {
                number: number(&file)?,
                link: e.path(),
                age: link_age(&e.path()),
            })
        })
        .collect();
    gens.sort_by_key(|g| g.number);
    let current = std::fs::read_link(profile)
        .ok()
        .and_then(|t| number(&t.file_name()?.to_string_lossy()));
    (gens, current)
}

/// The generations to delete: all but the current one, the newest `keep`, those
/// younger than `since`, and the one the machine booted (until reboot).
fn to_delete(
    gens: &[Generation],
    current: Option<u64>,
    keep: usize,
    since: Duration,
    booted: Option<&Path>,
) -> Vec<u64> {
    let newest: Vec<u64> = gens.iter().rev().take(keep).map(|g| g.number).collect();
    gens.iter()
        .filter(|g| Some(g.number) != current)
        .filter(|g| !newest.contains(&g.number))
        .filter(|g| g.age.is_none_or(|a| a > since))
        .filter(|g| {
            booted.is_none_or(|b| std::fs::canonicalize(&g.link).ok().as_deref() != Some(b))
        })
        .map(|g| g.number)
        .collect()
}

enum Action {
    /// nix-env --delete-generations on a profile (sudo for the system)
    Generations {
        profile: PathBuf,
        numbers: Vec<u64>,
        sudo: bool,
    },
    /// delete these links (old profile, result links, direnv shells)
    Unlink(Vec<PathBuf>),
}

struct Item {
    what: String,
    detail: String,
    /// GC root links this item lets go of
    links: Vec<String>,
    action: Action,
    frees: u64,
}

/// What dropping `gone` (GC root links) would free beyond today's garbage.
struct Sim<'a> {
    st: &'a Store,
    roots: Vec<(String, u32)>,
    live_now: u64,
}

impl Sim<'_> {
    fn live_set(&self, gone: &[&str]) -> Vec<u32> {
        let keep: Vec<u32> = self
            .roots
            .iter()
            .filter(|(l, _)| !gone.contains(&l.as_str()))
            .map(|(_, t)| *t)
            .collect();
        let mut seen = vec![false; self.st.len()];
        self.st.reach(&keep, &|_| false, &mut seen)
    }
    fn live_without(&self, gone: &[&str]) -> u64 {
        self.st.sum(&self.live_set(gone))
    }
    /// How many store paths garbage collection deletes once `gone` is gone.
    fn dead_count(&self, gone: &[&str]) -> usize {
        self.st.len().saturating_sub(self.live_set(gone).len())
    }
    fn frees(&self, gone: &[&str]) -> u64 {
        self.live_now.saturating_sub(self.live_without(gone))
    }
}

fn session_uses(profile: &Path) -> bool {
    let bin = profile.join("bin");
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|p| Path::new(p) == bin)
}

pub fn run_clean(o: Opts) -> Result<()> {
    let since = parse_duration(&o.keep_since)?;
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    if tty {
        eprint!("{}", dim(" measuring…"));
    }
    let st = Store::load()?;
    let roots: Vec<(String, u32)> = gc_roots()
        .into_iter()
        .filter_map(|(l, t)| Some((l, st.find(&t)?)))
        .collect();
    let total: u64 = st.size.iter().sum();
    let mut sim = Sim {
        st: &st,
        roots,
        live_now: 0,
    };
    sim.live_now = sim.live_without(&[]);
    let garbage = total.saturating_sub(sim.live_now);
    let booted = std::fs::canonicalize("/run/booted-system").ok();
    let root_links: Vec<String> = sim.roots.iter().map(|(l, _)| l.clone()).collect();

    let mut items: Vec<Item> = vec![];
    let link_strings =
        |ps: &[PathBuf]| -> Vec<String> { ps.iter().map(|p| p.display().to_string()).collect() };

    // generations: the system, then your own profiles
    let user_dir = apps_profile()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut profiles: Vec<(PathBuf, bool, String)> = vec![(
        PathBuf::from("/nix/var/nix/profiles/system"),
        true,
        "system".into(),
    )];
    let mut names: Vec<String> = std::fs::read_dir(&user_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-link") && n != "pkg")
        .collect();
    names.sort();
    for n in names {
        let label = if n == "manax" {
            "app profile".to_string()
        } else {
            format!("{n} profile")
        };
        profiles.push((user_dir.join(&n), false, label));
    }
    let mut kept_all: Vec<String> = vec![];
    for (profile, sudo, label) in &profiles {
        let (gens, current) = generations(profile);
        let numbers = to_delete(&gens, current, o.keep, since, booted.as_deref());
        if numbers.is_empty() {
            if !gens.is_empty() {
                kept_all.push(format!("{label} {}", gens.len()));
            }
            continue;
        }
        let links: Vec<PathBuf> = gens
            .iter()
            .filter(|g| numbers.contains(&g.number))
            .map(|g| g.link.clone())
            .collect();
        let oldest = gens
            .iter()
            .find(|g| numbers.contains(&g.number))
            .map(|g| g.age);
        let kept = gens.len() - numbers.len();
        items.push(Item {
            what: format!(
                "{label}: {} old generation{}",
                numbers.len(),
                if numbers.len() == 1 { "" } else { "s" }
            ),
            detail: format!(
                "keeps {kept} (current, newest {}{}); deletes ones between #{} and #{}, the oldest from {}{}",
                o.keep,
                if since.is_zero() {
                    String::new()
                } else {
                    format!(", younger than {}", o.keep_since)
                },
                numbers.first().unwrap_or(&0),
                numbers.last().unwrap_or(&0),
                ago(oldest.flatten()),
                if *sudo { " · sudo" } else { "" }
            ),
            links: link_strings(&links),
            action: Action::Generations {
                profile: profile.clone(),
                numbers,
                sudo: *sudo,
            },
            frees: 0,
        });
    }

    // the old pkg profile (manax's name before the rename)
    let pkg = user_dir.join("pkg");
    let pkg_links: Vec<PathBuf> = std::fs::read_dir(&user_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n == "pkg" || n.to_string_lossy().starts_with("pkg-"))
        })
        .collect();
    if !pkg_links.is_empty() {
        if session_uses(&pkg) {
            note(
                "the old pkg profile stays: this session still uses it (log out and back in, then run mx clean again)",
            );
        } else {
            items.push(Item {
                what: "old pkg profile".into(),
                detail: "manax's profile from before the rename; nothing uses it".into(),
                links: link_strings(&pkg_links),
                action: Action::Unlink(pkg_links),
                frees: 0,
            });
        }
    }

    // result links and direnv shells under your home
    let h = home().display().to_string();
    let pinned: Vec<PathBuf> = root_links
        .iter()
        .filter(|l| {
            l.starts_with(&format!("{h}/")) && !l.starts_with(&user_dir.display().to_string())
        })
        .map(PathBuf::from)
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name == "result"
                || name.starts_with("result-")
                || p.components().any(|c| c.as_os_str() == ".direnv")
        })
        .filter(|p| link_age(p).is_none_or(|a| a > since))
        .collect();
    if !pinned.is_empty() {
        let example = pinned[0].display().to_string().replacen(&h, "~", 1);
        let item = Item {
            what: format!(
                "{} result link{} / dev shell{}",
                pinned.len(),
                if pinned.len() == 1 { "" } else { "s" },
                if pinned.len() == 1 { "" } else { "s" }
            ),
            detail: if since.is_zero() {
                format!("e.g. {example}")
            } else {
                format!("older than {}, e.g. {example}", o.keep_since)
            },
            links: link_strings(&pinned),
            action: Action::Unlink(pinned),
            frees: 0,
        };
        if o.roots {
            items.push(item);
        } else {
            let gone: Vec<&str> = item.links.iter().map(String::as_str).collect();
            let f = sim.frees(&gone);
            if f > 0 {
                note(&format!(
                    "{} would free {} more (mx clean --roots)",
                    item.what,
                    human_size(f)
                ));
            }
        }
    }

    for it in &mut items {
        let gone: Vec<&str> = it.links.iter().map(String::as_str).collect();
        it.frees = sim.frees(&gone);
    }
    let all_links: Vec<&str> = items
        .iter()
        .flat_map(|i| i.links.iter().map(String::as_str))
        .collect();
    let all_frees = sim.frees(&all_links);
    if tty {
        eprint!("\r\x1b[K");
    }

    // the plan
    let mut t = ui::new_table(&["#", "what", "frees", "details"]);
    for (i, it) in items.iter().enumerate() {
        t.add_row(vec![
            Cell::new(i + 1).fg(comfy_table::Color::Cyan),
            Cell::new(&it.what).add_attribute(comfy_table::Attribute::Bold),
            Cell::new(human_size(it.frees)).set_alignment(CellAlignment::Right),
            Cell::new(dim(&it.detail)),
        ]);
    }
    t.add_row(vec![
        Cell::new(""),
        Cell::new("garbage"),
        Cell::new(human_size(garbage)).set_alignment(CellAlignment::Right),
        Cell::new(dim("already unused; always collected")),
    ]);
    println!("{t}");
    let shared = all_frees.saturating_sub(items.iter().map(|i| i.frees).sum());
    println!(
        " {} {}{}",
        bold("all together:"),
        bold(&human_size(all_frees + garbage)),
        if shared > 0 {
            dim(&format!(
                "  (includes {} that only goes once several of these are gone)",
                human_size(shared)
            ))
        } else {
            String::new()
        }
    );
    if !kept_all.is_empty() {
        println!(
            " {}",
            dim(&format!(
                "kept, every generation of: {} (newest {} or younger than {} stay; --keep, --keep-since)",
                kept_all.join(", "),
                o.keep,
                o.keep_since
            ))
        );
    }
    if o.dry {
        return Ok(());
    }

    // choose
    let chosen: Vec<usize> = if items.is_empty() {
        if garbage == 0 {
            println!(" {} nothing to clean", green("✓"));
            return Ok(());
        }
        if !(o.yes
            || ui::confirm(
                &format!("collect {} of garbage?", human_size(garbage)),
                true,
            ))
        {
            bail!("cancelled");
        }
        vec![]
    } else if o.yes {
        (0..items.len()).collect()
    } else if !ui::interactive() {
        bail!(
            "nothing done: run it in a terminal to choose, or pass --yes for all of it (--dry only shows)"
        );
    } else {
        let rows: Vec<Vec<String>> = items
            .iter()
            .map(|i| vec![i.what.clone(), human_size(i.frees)])
            .collect();
        ui::pick(
            "clean which? (garbage is always collected)",
            &["what", "frees"],
            &rows,
            true,
        )?
    };

    let gone: Vec<&str> = chosen
        .iter()
        .flat_map(|&i| items[i].links.iter().map(String::as_str))
        .collect();
    let expect = sim.dead_count(&gone);
    let before = free_space();
    let mut system_changed = false;
    for i in chosen.iter().copied() {
        match &items[i].action {
            Action::Generations {
                profile,
                numbers,
                sudo,
            } => {
                step(&format!("deleting {}", items[i].what));
                let nums: Vec<String> = numbers.iter().map(u64::to_string).collect();
                let mut cmd = if *sudo {
                    Command::new("sudo")
                } else {
                    Command::new("nix-env")
                };
                if *sudo {
                    cmd.arg("nix-env");
                }
                cmd.arg("--profile")
                    .arg(profile)
                    .arg("--delete-generations")
                    .args(&nums);
                run(&mut cmd)?;
                system_changed |= *sudo;
            }
            Action::Unlink(paths) => {
                step(&format!("removing {}", items[i].what));
                for p in paths {
                    if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
                        std::fs::remove_dir_all(p)?;
                    } else {
                        std::fs::remove_file(p)?;
                    }
                }
            }
        }
    }
    if system_changed {
        // drop the deleted generations from the boot menu, like nixos-rebuild boot does
        step("updating the boot menu");
        if let Err(e) = crate::sys::sudo_auth().and_then(|()| {
            crate::progress::command_box(
                "updating the boot menu",
                Command::new("sudo")
                    .args(["/run/current-system/bin/switch-to-configuration", "boot"]),
                crate::progress::Watch::default(),
            )
        }) {
            warn(&format!(
                "boot menu not updated ({e:#}); the next rebuild does it"
            ));
        }
    }
    step("collecting garbage (can take a minute)");
    let text = crate::progress::command_box(
        "collecting garbage",
        Command::new("nix-store").arg("--gc"),
        crate::progress::Watch {
            summary: Some(deleted_so_far),
            progress: (expect > 0).then(|| {
                Box::new(move |log: &[String]| Some((deleted(log) as f64 / expect as f64).min(1.0)))
                    as crate::progress::Gauged
            }),
            ..Default::default()
        },
    )?;
    if let Some(line) = text.lines().rev().find(|l| l.contains("freed")) {
        note(line.trim());
    }
    if o.optimise {
        step("deduplicating identical files (nix-store --optimise; slow)");
        crate::progress::command_box(
            "deduplicating",
            Command::new("nix-store").arg("--optimise"),
            crate::progress::Watch::default(),
        )?;
    }
    let after = free_space();
    match (before, after) {
        (Some(b), Some(a)) if a > b => {
            println!(
                "{} {} more free ({} free now)",
                green("✓"),
                bold(&human_size(a - b)),
                human_size(a)
            )
        }
        _ => println!("{} done", green("✓")),
    }
    Ok(())
}

fn free_space() -> Option<u64> {
    let out = capture(Command::new("df").args(["-B1", "--output=avail", "/nix/store"])).ok()?;
    out.lines().nth(1)?.trim().parse().ok()
}

/// The garbage collection row: "1204 paths deleted".
fn deleted(log: &[String]) -> usize {
    log.iter()
        .filter(|l| l.starts_with("deleting '/nix/store/"))
        .count()
}

fn deleted_so_far(log: &[String]) -> String {
    let n = deleted(log);
    if n == 0 {
        "finding what's unused".into()
    } else {
        format!("{n} paths deleted")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(
            parse_duration("7d").unwrap(),
            Duration::from_secs(7 * 86400)
        );
        assert_eq!(
            parse_duration("12h").unwrap(),
            Duration::from_secs(12 * 3600)
        );
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert!(parse_duration("soon").is_err());
    }

    #[test]
    fn keeps() {
        let g = |n: u64, days: u64| Generation {
            number: n,
            link: PathBuf::from(format!("/x/p-{n}-link")),
            age: Some(Duration::from_secs(days * 86400)),
        };
        let gens = vec![g(1, 30), g(2, 20), g(3, 10), g(4, 5), g(5, 1), g(6, 0)];
        // current 5, keep newest 2 (6, 5), keep under 7 days (4, 5, 6)
        assert_eq!(
            to_delete(&gens, Some(5), 2, Duration::from_secs(7 * 86400), None),
            vec![1, 2, 3]
        );
        // keep 1, no time window: everything but the current and the newest
        assert_eq!(
            to_delete(&gens, Some(3), 1, Duration::ZERO, None),
            vec![1, 2, 4, 5]
        );
    }
}
