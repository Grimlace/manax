//! Finds apps on this machine that no profile accounts for: GUI apps that other NixOS
//! modules install, `nix profile` installs, flatpaks installed by hand, and binaries or
//! AppImages dropped into ~/.local/bin or ~/Applications.
use crate::ctx::home;
use crate::files::{Catalog, HostCfg};
use crate::sys::{self, Running};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::Command;

pub struct Stray {
    pub name: String,
    /// where it came from: "system", "nix profile", "flatpak", "~/.local/bin", ...
    pub kind: String,
    pub detail: String,
}

pub fn strays(cat: &Catalog, host: &HostCfg, running: &Running) -> Vec<Stray> {
    let ignored: HashSet<String> = host.list("ignore").into_iter().collect();
    let catalog: HashSet<String> = cat.all_apps().into_iter().collect();
    let flatpak_ids: HashSet<String> = cat
        .all_apps()
        .iter()
        .filter_map(|a| cat.spec(a).id)
        .collect();

    // What manax accounts for: store paths and package names of installed catalog apps.
    let mut roots = HashSet::new();
    let mut names: HashSet<String> = catalog.clone();
    for app in running.apps.values() {
        if let Some(p) = &app.path {
            roots.insert(p.clone());
        }
        if let Some(n) = &app.pname {
            names.insert(n.clone());
        }
        names.extend(app.matches.iter().cloned());
    }
    for a in &catalog {
        let s = cat.spec(a);
        names.extend(s.matches);
        if let Some(attr) = s.attr {
            names.insert(attr.rsplit('.').next().unwrap_or(&attr).to_string());
        }
    }

    let mut out: Vec<Stray> = Vec::new();
    let mut seen = HashSet::new();
    let mut keep = |s: Stray, out: &mut Vec<Stray>| {
        if !ignored.contains(&s.name) && seen.insert(s.name.clone()) {
            out.push(s);
        }
    };

    // 1. GUI apps in the system/user profile that no catalog app provides
    let user = std::env::var("USER").unwrap_or_default();
    let mut desktop: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for dir in [
        "/run/current-system/sw/share/applications".to_string(),
        format!("/etc/profiles/per-user/{user}/share/applications"),
        sys::apps_profile()
            .join("share/applications")
            .display()
            .to_string(),
    ] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let Some(title) = visible_app_name(&path) else {
                continue;
            };
            // Follow the symlink chain: the first store path is the package as installed
            // (e.g. `krita`), later ones are what it wraps (`krita-unwrapped`).
            let hops = store_hops(&path);
            let Some((_, first_name)) = hops.first() else {
                continue;
            };
            let pname = sys::pname_of_store_name(first_name);
            let accounted = hops.iter().any(|(root, name)| {
                let p = sys::pname_of_store_name(name);
                roots.contains(root)
                    || names.contains(&p)
                    || names.contains(strip_wrapper_suffix(&p))
            });
            if accounted || pname.starts_with("nixos-") {
                continue;
            }
            desktop
                .entry(strip_wrapper_suffix(&pname).to_string())
                .or_default()
                .push(title);
        }
    }
    for (pname, mut titles) in desktop {
        titles.sort();
        titles.dedup();
        keep(
            Stray {
                name: pname,
                kind: "system".into(),
                detail: titles.join(", "),
            },
            &mut out,
        );
    }

    // 2. `nix profile install` leftovers
    if let Ok(json) = sys::capture(sys::nix().args(["profile", "list", "--json"]))
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&json)
        && let Some(els) = v["elements"].as_object()
    {
        for name in els.keys() {
            keep(
                Stray {
                    name: name.clone(),
                    kind: "nix profile".into(),
                    detail: "nix profile remove ".to_string() + name,
                },
                &mut out,
            );
        }
    }

    // 3. flatpaks not declared in the catalog
    if sys::have("flatpak")
        && let Ok(list) =
            sys::capture(Command::new("flatpak").args(["list", "--app", "--columns=application"]))
    {
        for id in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if !flatpak_ids.contains(id) && !ignored.contains(id) {
                keep(
                    Stray {
                        name: crate::flatpak::short(id),
                        kind: "flatpak".into(),
                        detail: id.to_string(),
                    },
                    &mut out,
                );
            }
        }
    }

    // commands an AppImage installed for itself belong to that AppImage
    let helpers: HashSet<std::path::PathBuf> = crate::appimage::list()
        .into_iter()
        .flat_map(|l| l.helpers)
        .collect();
    // 4. binaries and AppImages outside Nix
    let local_bin = home().join(".local/bin");
    if let Ok(entries) = std::fs::read_dir(&local_bin) {
        for e in entries.flatten() {
            let p = e.path();
            if helpers.contains(&p) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            let points_to_nix = meta.is_symlink()
                && std::fs::canonicalize(&p).is_ok_and(|r| r.starts_with("/nix/store"));
            if points_to_nix || !(meta.is_file() || meta.is_symlink()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            keep(
                Stray {
                    name,
                    kind: "~/.local/bin".into(),
                    detail: p.display().to_string(),
                },
                &mut out,
            );
        }
    }
    // 5. ~/AppImages: managed by `mx ap` (launcher entries), but not in the config
    for l in crate::appimage::list() {
        keep(
            Stray {
                name: l.name,
                kind: "appimage".into(),
                detail: l.file.display().to_string(),
            },
            &mut out,
        );
    }
    if let Ok(entries) = std::fs::read_dir(home().join("Applications")) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.to_lowercase().ends_with(".appimage") {
                keep(
                    Stray {
                        name,
                        kind: "~/Applications".into(),
                        detail: e.path().display().to_string(),
                    },
                    &mut out,
                );
            }
        }
    }
    out
}

/// Store paths a symlink passes through, in order: [(store root, name)].
fn store_hops(path: &Path) -> Vec<(String, String)> {
    let mut hops = Vec::new();
    let mut p = path.to_path_buf();
    for _ in 0..16 {
        let Ok(target) = std::fs::read_link(&p) else {
            break;
        };
        let target = if target.is_absolute() {
            target
        } else {
            p.parent().unwrap_or(Path::new("/")).join(target)
        };
        if let Some(h) = sys::store_root(&target) {
            hops.push(h);
        }
        p = target;
    }
    if let Ok(real) = std::fs::canonicalize(path)
        && let Some(h) = sys::store_root(&real)
        && !hops.contains(&h)
    {
        hops.push(h);
    }
    hops
}

/// "krita-unwrapped" -> "krita", "emacs-pgtk-with-packages" -> "emacs-pgtk"
fn strip_wrapper_suffix(p: &str) -> &str {
    ["-unwrapped", "-with-packages", "-wrapped", "-fhs"]
        .iter()
        .fold(p, |s, suf| s.strip_suffix(suf).unwrap_or(s))
}

/// The Name= of a desktop entry that shows up in launchers, or None if it's hidden.
fn visible_app_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        match line.split_once('=') {
            Some(("NoDisplay" | "Hidden", v)) if v.trim() == "true" => return None,
            Some(("Type", v)) if v.trim() != "Application" => return None,
            Some(("Name", v)) if name.is_none() => name = Some(v.trim().to_string()),
            _ => {}
        }
    }
    name
}
