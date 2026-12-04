//! A short "what changed" after a rebuild: one row per app added / removed / updated,
//! sized together with the dependencies only it brought in, plus disk usage before
//! and after. Replaces nix's full path-by-path listing.
use crate::sys::{capture, human_size, nix};
use crate::ui::{self, dim};
use comfy_table::{Attribute, Cell, CellAlignment, Color};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Every store path a profile/system needs: its size and what it references.
struct Closure {
    size: HashMap<String, u64>,
    refs: HashMap<String, Vec<String>>,
}

fn base(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_string()
}

impl Closure {
    fn load(root: &Path) -> Option<Closure> {
        let out = capture(
            nix()
                .args(["path-info", "-r", "--json", "--json-format", "2"])
                .arg(root),
        )
        .ok()?;
        let json: serde_json::Value = serde_json::from_str(&out).ok()?;
        let map = json.get("info").unwrap_or(&json).as_object()?;
        let mut c = Closure {
            size: HashMap::new(),
            refs: HashMap::new(),
        };
        for (k, v) in map {
            let k = base(k);
            c.size.insert(k.clone(), v["narSize"].as_u64().unwrap_or(0));
            let refs = v["references"]
                .as_array()
                .map(|a| a.iter().filter_map(|r| r.as_str()).map(base).collect())
                .unwrap_or_default();
            c.refs.insert(k, refs);
        }
        Some(c)
    }

    fn total(&self) -> u64 {
        self.size.values().sum()
    }

    fn paths(&self) -> HashSet<&String> {
        self.size.keys().collect()
    }

    /// Everything `start` pulls in (itself included).
    fn closure_of(&self, start: &str) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut stack = vec![start.to_string()];
        while let Some(p) = stack.pop() {
            if seen.insert(p.clone())
                && let Some(r) = self.refs.get(&p)
            {
                stack.extend(r.iter().filter(|x| !seen.contains(*x)).cloned());
            }
        }
        seen
    }
}

/// name -> (store path basename, version), from a build's state.json
fn apps_of(state: &Path) -> BTreeMap<String, (Option<String>, String)> {
    // builds made before the rename keep it under .../pkg/state.json
    let old = PathBuf::from(state.to_string_lossy().replace("/manax/", "/pkg/"));
    let state = if state.exists() { state } else { old.as_path() };
    let Ok(text) = std::fs::read_to_string(state) else {
        return BTreeMap::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeMap::new();
    };
    v["apps"]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, a)| {
                    (
                        k.clone(),
                        (
                            a["path"].as_str().map(base),
                            a["version"].as_str().unwrap_or("").to_string(),
                        ),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn signed(bytes: i128) -> String {
    let s = human_size(bytes.unsigned_abs() as u64);
    if bytes > 0 {
        format!("+{s}")
    } else if bytes < 0 {
        format!("−{s}")
    } else {
        "±0".into()
    }
}

/// Print the summary between two builds of a profile or system.
/// `state` is where that build keeps manax's state.json, relative to its root.
pub fn summarize(label: &str, before: &Path, after: &Path, state: &str) {
    if before == after {
        return;
    }
    let (Some(old), Some(new)) = (Closure::load(before), Closure::load(after)) else {
        return;
    };
    let old_apps = apps_of(&before.join(state));
    let new_apps = apps_of(&after.join(state));
    let (old_paths, new_paths) = (old.paths(), new.paths());
    let gone: HashSet<&String> = old_paths.difference(&new_paths).copied().collect();
    let added: HashSet<&String> = new_paths.difference(&old_paths).copied().collect();

    // Size of what this app alone brought in / took away, and how many deps that is.
    let own = |c: &Closure, path: &str, changed: &HashSet<&String>| -> (u64, usize) {
        let mine: Vec<String> = c
            .closure_of(path)
            .into_iter()
            .filter(|p| changed.contains(p))
            .collect();
        (
            mine.iter()
                .map(|p| c.size.get(p).copied().unwrap_or(0))
                .sum(),
            mine.len().saturating_sub(1),
        )
    };

    // The same app on the other side (system <-> app profile) means it moved, not that it came or went.
    let other = if label == "system" {
        apps_of(&crate::sys::apps_profile().join("share/manax/state.json"))
    } else {
        apps_of(Path::new("/run/current-system/etc/manax/state.json"))
    };
    let elsewhere = if label == "system" {
        "app profile"
    } else {
        "system"
    };

    let mut rows: Vec<(&str, Color, String, String, i128, usize)> = vec![];
    let (mut moved_out, mut moved_in): (Vec<&str>, Vec<&str>) = (vec![], vec![]);
    let names: std::collections::BTreeSet<&String> =
        old_apps.keys().chain(new_apps.keys()).collect();
    for name in names {
        match (old_apps.get(name), new_apps.get(name)) {
            (Some((op, _)), None) => {
                if other.contains_key(name) {
                    moved_out.push(name.as_str());
                    continue;
                }
                let (bytes, deps) = op.as_deref().map(|p| own(&old, p, &gone)).unwrap_or((0, 0));
                rows.push((
                    "✗",
                    Color::Red,
                    name.clone(),
                    "removed".into(),
                    -(bytes as i128),
                    deps,
                ));
            }
            (None, Some((np, _))) => {
                if other.contains_key(name) {
                    moved_in.push(name.as_str());
                    continue;
                }
                let (bytes, deps) = np
                    .as_deref()
                    .map(|p| own(&new, p, &added))
                    .unwrap_or((0, 0));
                rows.push((
                    "+",
                    Color::Green,
                    name.clone(),
                    "added".into(),
                    bytes as i128,
                    deps,
                ));
            }
            (Some((op, ov)), Some((np, nv))) if op != np => {
                let (out, _) = op.as_deref().map(|p| own(&old, p, &gone)).unwrap_or((0, 0));
                let (inn, deps) = np
                    .as_deref()
                    .map(|p| own(&new, p, &added))
                    .unwrap_or((0, 0));
                let what = if ov != nv && !ov.is_empty() {
                    format!("{ov} → {nv}")
                } else {
                    "rebuilt".into()
                };
                rows.push((
                    "↻",
                    Color::Yellow,
                    name.clone(),
                    what,
                    inn as i128 - out as i128,
                    deps,
                ));
            }
            _ => {}
        }
    }

    // Moves between system and app profile: one line, not one row per app.
    let few = |v: &[&str]| -> String {
        let mut s = v.iter().take(4).copied().collect::<Vec<_>>().join(", ");
        if v.len() > 4 {
            s.push_str(&format!(" +{} more", v.len() - 4));
        }
        s
    };
    for (v, icon, dir) in [(&moved_out, "→", "to"), (&moved_in, "←", "from")] {
        if !v.is_empty() {
            let n = v.len();
            rows.push((
                icon,
                Color::Blue,
                format!("{n} app{}", if n == 1 { "" } else { "s" }),
                format!("moved {dir} {elsewhere}: {}", few(v)),
                0,
                0,
            ));
        }
    }

    let (before_total, after_total) = (old.total(), new.total());
    let mut t = ui::new_table(&["", label, "change", "size", "deps"]);
    for (icon, color, name, what, bytes, deps) in &rows {
        t.add_row(vec![
            Cell::new(icon).fg(*color),
            Cell::new(name).add_attribute(Attribute::Bold),
            Cell::new(what),
            Cell::new(if icon == &"→" || icon == &"←" {
                String::new()
            } else {
                signed(*bytes)
            })
            .set_alignment(CellAlignment::Right),
            Cell::new(if *deps > 0 {
                deps.to_string()
            } else {
                String::new()
            })
            .set_alignment(CellAlignment::Right),
        ]);
    }
    if rows.is_empty() {
        t.add_row(vec![
            Cell::new("·"),
            Cell::new("(no app changes)"),
            Cell::new(format!("{} paths changed", gone.len() + added.len())),
            Cell::new(signed(after_total as i128 - before_total as i128))
                .set_alignment(CellAlignment::Right),
            Cell::new(""),
        ]);
    }
    println!("{t}");
    let delta = after_total as i128 - before_total as i128;
    let freed = if delta < 0 {
        dim("  (space is freed by the weekly cleanup, or now: nix-collect-garbage)")
    } else {
        String::new()
    };
    println!(
        " {} {} → {} ({}){freed}",
        dim(&format!("{label} disk use:")),
        human_size(before_total),
        human_size(after_total),
        signed(delta)
    );
}
