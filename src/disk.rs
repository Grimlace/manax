//! `mx disk`: where the disk space goes.
//!
//! - every disk: used / free, as a bar
//! - a tree of what fills it, by folder. The Nix store is split by what keeps each path
//!   alive: this system, your apps, older generations and other GC roots, and garbage
//! - apps by profile: what turning a profile off would free
//! - the biggest apps (Nix, flatpaks, AppImages), with what removing each would free
//!
//! Store sizes come from Nix's database (uncompressed NAR sizes) and its GC roots, so no
//! store directory is ever walked. Folders are measured with `du`.
use crate::ctx::{Ctx, home};
use crate::files::Catalog;
use crate::sys::{Running, apps_profile, capture, human_size, nix, pname_of_store_name};
use crate::ui::{self, bold, dim};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ---------- drawing ----------

const PARTIAL: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

/// A bar `width` cells wide, filled to `frac`, with 1/8-cell precision.
fn bar(frac: f64, width: usize, paint: fn(&str) -> String) -> String {
    let eighths = (frac.clamp(0.0, 1.0) * width as f64 * 8.0).round() as usize;
    let (full, rest) = (eighths / 8, eighths % 8);
    let mut s = "█".repeat(full.min(width));
    if full < width {
        s.push_str(PARTIAL[rest]);
    }
    let used = full + usize::from(full < width && rest > 0);
    format!(
        "{}{}",
        paint(&s),
        dim(&"·".repeat(width.saturating_sub(used)))
    )
}

fn pct(part: u64, whole: u64) -> String {
    if whole == 0 {
        return String::new();
    }
    let p = part as f64 * 100.0 / whole as f64;
    if p < 1.0 {
        "<1%".into()
    } else {
        format!("{p:.0}%")
    }
}

fn cyan(s: &str) -> String {
    if s.is_empty() { s.into() } else { ui::blue(s) }
}
fn magenta(s: &str) -> String {
    paint("35", s)
}
fn paint(code: &str, s: &str) -> String {
    // same rule as ui: color only on a terminal
    if ui::bold("x") == "x" {
        s.into()
    } else {
        format!("\x1b[{code}m{s}\x1b[0m")
    }
}

fn width() -> usize {
    terminal_size::terminal_size()
        .map(|(w, _)| w.0 as usize)
        .unwrap_or(100)
        .clamp(60, 140)
}

// ---------- the Nix store as a graph ----------

fn base(p: &str) -> &str {
    p.strip_prefix("/nix/store/")
        .unwrap_or(p)
        .split('/')
        .next()
        .unwrap_or(p)
}

struct Store {
    names: Vec<String>,
    size: Vec<u64>,
    refs: Vec<Vec<u32>>,
    idx: HashMap<String, u32>,
}

impl Store {
    fn load() -> Result<Store> {
        let out = capture(nix().args(["path-info", "--all", "--json", "--json-format", "2"]))?;
        let v: serde_json::Value = serde_json::from_str(&out)?;
        let map = v
            .get("info")
            .unwrap_or(&v)
            .as_object()
            .context("unexpected `nix path-info` output")?;
        let mut s = Store {
            names: vec![],
            size: vec![],
            refs: vec![],
            idx: HashMap::new(),
        };
        for k in map.keys() {
            s.idx.insert(base(k).to_string(), s.names.len() as u32);
            s.names.push(base(k).to_string());
        }
        s.size = vec![0; s.names.len()];
        s.refs = vec![vec![]; s.names.len()];
        for (k, info) in map {
            let i = s.idx[base(k)] as usize;
            s.size[i] = info["narSize"].as_u64().unwrap_or(0);
            let refs: Vec<u32> = info["references"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r.as_str())
                .filter_map(|r| s.idx.get(base(r)).copied())
                .filter(|&r| r as usize != i)
                .collect();
            s.refs[i] = refs;
        }
        Ok(s)
    }

    fn find(&self, path: &str) -> Option<u32> {
        self.idx.get(base(path)).copied()
    }

    fn len(&self) -> usize {
        self.names.len()
    }

    /// Everything reachable from `roots` without entering `stop` paths, and not already
    /// in `seen` (which it marks).
    fn reach(&self, roots: &[u32], stop: &dyn Fn(u32) -> bool, seen: &mut [bool]) -> Vec<u32> {
        let mut out = vec![];
        let mut stack: Vec<u32> = roots.iter().copied().filter(|&r| !stop(r)).collect();
        while let Some(p) = stack.pop() {
            if std::mem::replace(&mut seen[p as usize], true) {
                continue;
            }
            out.push(p);
            for &r in &self.refs[p as usize] {
                if !seen[r as usize] && !stop(r) {
                    stack.push(r);
                }
            }
        }
        out
    }

    fn sum<'a>(&self, it: impl IntoIterator<Item = &'a u32>) -> u64 {
        it.into_iter().map(|&p| self.size[p as usize]).sum()
    }
}

/// What a group of GC roots is, and how to let go of it.
fn root_group(link: &str) -> (&'static str, Option<&'static str>) {
    if link.contains("/profiles/system-") {
        (
            "older system generations",
            Some("sudo nix-collect-garbage --delete-older-than 14d"),
        )
    } else if link.contains("/profiles/manax-") {
        (
            "older app profile generations",
            Some("nix-env -p ~/.local/state/nix/profiles/manax --delete-generations old"),
        )
    } else if link.contains("/profiles/pkg") {
        (
            "old pkg profile",
            Some("rm ~/.local/state/nix/profiles/pkg*"),
        )
    } else if link.starts_with("/proc/")
        || link.starts_with("{censored}")
        || link.starts_with("{memory")
    {
        ("running programs", Some("freed once they exit"))
    } else if link.starts_with("/run/booted-system") {
        ("booted system (until reboot)", None)
    } else if link.contains("/.direnv/") {
        (
            "dev shells (direnv)",
            Some("delete the project's .direnv folders"),
        )
    } else if link
        .rsplit('/')
        .next()
        .is_some_and(|n| n == "result" || n.starts_with("result-"))
    {
        (
            "build results (result links)",
            Some("delete the `result` links"),
        )
    } else if link.contains("/profiles/per-user/")
        || link.contains("/.nix-profile")
        || link.contains("/nix/profiles/")
    {
        ("other Nix profiles", None)
    } else {
        ("other GC roots", None)
    }
}

struct OldGroup {
    label: &'static str,
    hint: Option<&'static str>,
    roots: usize,
    only: u64,
}

struct AppUse {
    name: String,
    from: String,
    frees: u64,
    closure: Option<u64>,
}

struct StoreUse {
    total: u64,
    system: u64,
    apps: u64,
    old: Vec<OldGroup>,
    /// space several groups hold together: (who, size)
    old_shared: Vec<(String, u64)>,
    garbage: u64,
    apps_list: Vec<AppUse>,
    /// profile -> (frees, apps in it)
    profiles: BTreeMap<String, (u64, usize)>,
    profiles_shared: u64,
}

fn analyze(cat: Option<&Catalog>) -> Result<StoreUse> {
    let st = Store::load()?;
    let n = st.len();
    let total: u64 = st.size.iter().sum();

    // what this machine runs now: the system and the app profile
    let canon = |p: &Path| {
        std::fs::canonicalize(p)
            .ok()
            .map(|p| p.display().to_string())
    };
    let toplevel = canon(Path::new("/run/current-system")).and_then(|p| st.find(&p));
    let profile = canon(&apps_profile()).and_then(|p| st.find(&p));
    let cur_roots: Vec<u32> = toplevel.into_iter().chain(profile).collect();

    // each app's own store path(s). NixOS-option apps (steam) have none in state.json:
    // find their package in the system's package list by name.
    let running = Running::load();
    let system_path: Vec<u32> = toplevel
        .map(|t| {
            st.refs[t as usize]
                .iter()
                .copied()
                .filter(|&r| st.names[r as usize].ends_with("-system-path"))
                .flat_map(|sp| st.refs[sp as usize].clone())
                .collect()
        })
        .unwrap_or_default();
    let mut app_roots: Vec<(String, Vec<u32>)> = vec![];
    for (app, info) in &running.apps {
        let roots: Vec<u32> = match &info.path {
            Some(p) => st.find(p).into_iter().collect(),
            None => {
                let names: Vec<&str> = if info.matches.is_empty() {
                    vec![app.as_str()]
                } else {
                    info.matches.iter().map(String::as_str).collect()
                };
                system_path
                    .iter()
                    .copied()
                    .filter(|&r| {
                        let n = &st.names[r as usize];
                        names.contains(&pname_of_store_name(n.get(33..).unwrap_or(n)).as_str())
                    })
                    .collect()
            }
        };
        if !roots.is_empty() {
            app_roots.push((app.clone(), roots));
        }
    }
    app_roots.sort_by(|a, b| a.0.cmp(&b.0));
    let mut is_app_root = vec![false; n];
    for (_, rs) in &app_roots {
        for &r in rs {
            is_app_root[r as usize] = true;
        }
    }

    // base = what the system needs without any app; current = everything live now
    let mut in_base = vec![false; n];
    let base_paths = st.reach(&cur_roots, &|p| is_app_root[p as usize], &mut in_base);
    let mut in_current = vec![false; n];
    let current = st.reach(&cur_roots, &|_| false, &mut in_current);
    for (_, rs) in &app_roots {
        st.reach(rs, &|_| false, &mut in_current);
    }

    // which apps (and profiles) need each non-base path
    let profile_of = |app: &str| -> String {
        cat.and_then(|c| c.profile_of(app))
            .unwrap_or_else(|| "no profile".into())
    };
    let mut users: HashMap<u32, Vec<u16>> = HashMap::new();
    let mut closures: Vec<u64> = vec![];
    for (i, (_, rs)) in app_roots.iter().enumerate() {
        let mut seen = vec![false; n];
        let all = st.reach(rs, &|_| false, &mut seen);
        closures.push(st.sum(&all));
        for p in all {
            if !in_base[p as usize] {
                users.entry(p).or_default().push(i as u16);
            }
        }
    }
    let mut own = vec![0u64; app_roots.len()];
    let mut profiles: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    for (app, _) in &app_roots {
        profiles.entry(profile_of(app)).or_default().1 += 1;
    }
    let mut profiles_shared = 0;
    let mut apps_total = 0;
    for (p, us) in &users {
        let size = st.size[*p as usize];
        apps_total += size;
        if us.len() == 1 {
            own[us[0] as usize] += size;
        }
        let mut ps: Vec<String> = us
            .iter()
            .map(|&u| profile_of(&app_roots[u as usize].0))
            .collect();
        ps.sort();
        ps.dedup();
        if ps.len() == 1 {
            profiles.entry(ps.remove(0)).or_default().0 += size;
        } else {
            profiles_shared += size;
        }
    }
    let apps_list = app_roots
        .iter()
        .enumerate()
        .map(|(i, (app, _))| AppUse {
            name: app.clone(),
            from: profile_of(app),
            frees: own[i],
            closure: Some(closures[i]),
        })
        .collect();

    // everything else alive: GC roots outside the current system
    let roots_out =
        capture(Command::new("nix-store").args(["--gc", "--print-roots"])).unwrap_or_default();
    let mut groups: Vec<(&'static str, Option<&'static str>, Vec<u32>, usize)> = vec![];
    for line in roots_out.lines() {
        let Some((link, target)) = line.split_once(" -> ") else {
            continue;
        };
        let Some(t) = st.find(target) else { continue };
        if in_current[t as usize] {
            continue; // the running generation, or something it already holds
        }
        let (label, hint) = root_group(link);
        match groups.iter_mut().find(|g| g.0 == label) {
            Some(g) => {
                g.2.push(t);
                g.3 += 1;
            }
            None => groups.push((label, hint, vec![t], 1)),
        }
    }
    let mut holders: HashMap<u32, u32> = HashMap::new(); // path -> bitmask of groups
    for (gi, g) in groups.iter().enumerate() {
        let mut seen = vec![false; n];
        for p in st.reach(&g.2, &|p| in_current[p as usize], &mut seen) {
            *holders.entry(p).or_default() |= 1 << gi.min(31);
        }
    }
    let mut only = vec![0u64; groups.len()];
    let mut by_mask: HashMap<u32, u64> = HashMap::new();
    for (p, mask) in &holders {
        let size = st.size[*p as usize];
        if mask.count_ones() == 1 {
            only[mask.trailing_zeros() as usize] += size;
        } else {
            *by_mask.entry(*mask).or_default() += size;
        }
    }
    let mut old_shared: Vec<(String, u64)> = by_mask
        .into_iter()
        .map(|(mask, size)| {
            let who: Vec<&str> = (0..groups.len())
                .filter(|g| mask & (1 << (*g).min(31)) != 0)
                .map(|g| short_label(groups[g].0))
                .collect();
            (who.join(" + "), size)
        })
        .collect();
    old_shared.sort_by_key(|s| std::cmp::Reverse(s.1));
    let old: Vec<OldGroup> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| OldGroup {
            label: g.0,
            hint: g.1,
            roots: g.3,
            only: only[i],
        })
        .collect();
    let _ = (current, apps_total);
    let system = st.sum(&base_paths);
    let current_total: u64 = (0..n).filter(|&p| in_current[p]).map(|p| st.size[p]).sum();
    let old_total: u64 = holders.keys().map(|&p| st.size[p as usize]).sum();
    Ok(StoreUse {
        total,
        system,
        apps: current_total.saturating_sub(system),
        old,
        old_shared,
        garbage: total.saturating_sub(current_total + old_total),
        apps_list,
        profiles,
        profiles_shared,
    })
}

// ---------- folders ----------

#[derive(Default, Clone)]
struct Node {
    name: String,
    size: u64,
    children: Vec<Node>,
    /// a lower bound: some folders couldn't be read
    partial: bool,
    note: String,
    paint: Option<fn(&str) -> String>,
    /// always shown, whatever its size
    keep: bool,
}

/// `du` over `dir`, `depth` levels deep, as a tree. The Nix store is left out (its
/// size comes from Nix instead).
fn du_tree(dir: &Path, depth: usize) -> Node {
    let out = Command::new("du")
        .args([
            "-xB1",
            &format!("--max-depth={depth}"),
            "--exclude=/nix/store",
        ])
        .arg(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let (text, partial) = match out {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            !o.status.success(),
        ),
        Err(_) => (String::new(), true),
    };
    let mut sizes: BTreeMap<PathBuf, u64> = BTreeMap::new();
    for l in text.lines() {
        if let Some((s, p)) = l.split_once('\t') {
            sizes.insert(PathBuf::from(p), s.parse().unwrap_or(0));
        }
    }
    fn build(p: &Path, sizes: &BTreeMap<PathBuf, u64>, name: String) -> Node {
        let children = sizes
            .keys()
            .filter(|c| c.parent() == Some(p))
            .map(|c| {
                build(
                    c,
                    sizes,
                    c.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .collect();
        Node {
            name,
            size: *sizes.get(p).unwrap_or(&0),
            children,
            ..Default::default()
        }
    }
    let mut n = build(dir, &sizes, dir.display().to_string());
    n.partial = partial;
    n
}

/// Add `size` to the nodes along `path` (relative to `root`), creating them as needed,
/// and return the deepest one.
fn graft<'a>(root: &'a mut Node, rel: &Path) -> &'a mut Node {
    let mut cur = root;
    for comp in rel.components() {
        let name = comp.as_os_str().to_string_lossy().into_owned();
        let i = match cur.children.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                cur.children.push(Node {
                    name,
                    ..Default::default()
                });
                cur.children.len() - 1
            }
        };
        cur = &mut cur.children[i];
    }
    cur
}

fn add_along(root: &mut Node, rel: &Path, size: u64) {
    root.size += size;
    let mut cur = root;
    for comp in rel.components() {
        let name = comp.as_os_str().to_string_lossy().into_owned();
        let Some(i) = cur.children.iter().position(|c| c.name == name) else {
            return;
        };
        cur = &mut cur.children[i];
        cur.size += size;
    }
}

struct Mount {
    dev: String,
    root: String,
    target: PathBuf,
    fstype: String,
    source: String,
}

const REAL_FS: &[&str] = &[
    "ext4", "ext3", "ext2", "btrfs", "xfs", "f2fs", "zfs", "bcachefs", "vfat", "exfat", "ntfs",
    "ntfs3",
];

fn unescape(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\134", "\\")
}

/// Real filesystems, each part of a disk once (no bind mounts of something already listed).
fn mounts() -> Vec<Mount> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut all: Vec<Mount> = text
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(" - ")?;
            let f: Vec<&str> = a.split(' ').collect();
            let g: Vec<&str> = b.split(' ').collect();
            Some(Mount {
                dev: f.get(2)?.to_string(),
                root: unescape(f.get(3)?),
                target: PathBuf::from(unescape(f.get(4)?)),
                fstype: g.first()?.to_string(),
                source: g.get(1).unwrap_or(&"").to_string(),
            })
        })
        .filter(|m| REAL_FS.contains(&m.fstype.as_str()))
        .filter(|m| !m.target.starts_with("/nix/store/") && m.target.is_dir())
        .collect();
    all.sort_by_key(|m| m.target.as_os_str().len());
    let mut keep: Vec<Mount> = vec![];
    for m in all {
        let inside = keep.iter().any(|k| {
            k.dev == m.dev
                && (k.root == m.root
                    || (k.root == "/" && m.root != "/")
                    || m.root.starts_with(&format!("{}/", k.root)))
        });
        if !inside {
            keep.push(m);
        }
    }
    keep
}

struct Space {
    size: u64,
    used: u64,
    avail: u64,
}

fn space(target: &Path) -> Option<Space> {
    let out = capture(
        Command::new("df")
            .args(["-B1", "--output=size,used,avail"])
            .arg(target),
    )
    .ok()?;
    let nums: Vec<u64> = out
        .lines()
        .nth(1)?
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    Some(Space {
        size: *nums.first()?,
        used: *nums.get(1)?,
        avail: *nums.get(2)?,
    })
}

// ---------- the tree on screen ----------

type Paint = fn(&str) -> String;

/// One line of the tree: label (with tree lines), size, note, lower bound?, color, depth.
type Row = (String, u64, String, bool, Option<Paint>, u8);

struct Rows {
    lines: Vec<Row>,
}

/// Flatten the interesting part of a tree: children that are big enough (at least
/// `min` bytes, at most `top` per folder), one-child chains merged ("share/Steam").
fn flatten(node: &Node, prefix: &str, depth: usize, min: u64, top: usize, rows: &mut Rows) {
    let mut kids: Vec<&Node> = node
        .children
        .iter()
        .filter(|c| c.size >= min || c.keep)
        .collect();
    kids.sort_by(|a, b| b.keep.cmp(&a.keep).then(b.size.cmp(&a.size)));
    let hidden: Vec<&Node> = node
        .children
        .iter()
        .filter(|c| !(c.size >= min || c.keep))
        .collect();
    let mut shown: Vec<Node> = kids.iter().take(top).map(|n| (*n).clone()).collect();
    let rest: u64 = kids.iter().skip(top).map(|n| n.size).sum::<u64>()
        + hidden.iter().map(|n| n.size).sum::<u64>();
    let rest_n = kids.len().saturating_sub(top) + hidden.len();
    if rest_n > 0 && rest >= min {
        shown.push(Node {
            name: format!("{rest_n} more"),
            size: rest,
            note: String::new(),
            paint: Some(dim),
            ..Default::default()
        });
    }
    for (i, kid) in shown.iter().enumerate() {
        let last = i + 1 == shown.len();
        let mut k = kid.clone();
        // merge chains: a folder that is mostly one subfolder
        while depth > 1
            && k.children.len() == 1
            && k.children[0].size * 10 >= k.size * 9
            && k.note.is_empty()
        {
            let c = k.children.remove(0);
            k = Node {
                name: format!("{}/{}", k.name, c.name),
                ..c
            };
        }
        let branch = if last { "└─ " } else { "├─ " };
        let name = format!("{prefix}{branch}{}", k.name);
        let level = prefix.chars().count() as u8 / 3 + 1;
        rows.lines
            .push((name, k.size, k.note.clone(), k.partial, k.paint, level));
        if depth > 1 {
            let next = format!("{prefix}{}", if last { "   " } else { "│  " });
            flatten(&k, &next, depth - 1, min, top, rows);
        }
    }
}

fn print_rows(rows: &Rows, scale: u64, total_for_pct: u64) {
    let w = width();
    let name_w = rows
        .lines
        .iter()
        .map(|r| r.0.chars().count())
        .max()
        .unwrap_or(10)
        .min(w.saturating_sub(44).max(24));
    let bar_w = (w.saturating_sub(name_w + 24)).clamp(10, 28);
    for (name, size, note, partial, paint, level) in &rows.lines {
        let shown: String = if name.chars().count() > name_w {
            let keep: String = name.chars().take(name_w - 1).collect();
            format!("{keep}…")
        } else {
            name.clone()
        };
        let pad = " ".repeat(name_w.saturating_sub(shown.chars().count()));
        let (tree, label) = split_tree(&shown);
        let label = match paint {
            Some(p) => p(label),
            None if *level == 1 => bold(label),
            None => label.to_string(),
        };
        let size_s = format!("{}{}", if *partial { "≥" } else { "" }, human_size(*size));
        let color: fn(&str) -> String = paint.unwrap_or(match level {
            1 => cyan,
            2 => ui::green,
            _ => ui::yellow,
        });
        println!(
            " {}{label}{pad}  {:>9}  {}  {:>4}  {}",
            dim(tree),
            size_s,
            bar(*size as f64 / scale.max(1) as f64, bar_w, color),
            pct(*size, total_for_pct),
            dim(note)
        );
    }
}

/// "│  ├─ name" -> ("│  ├─ ", "name")
fn split_tree(s: &str) -> (&str, &str) {
    let i = s
        .char_indices()
        .find(|(_, c)| !"│├└─ ".contains(*c))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s.split_at(i)
}

// ---------- the command ----------

pub fn run(ctx: Option<&Ctx>, dir: Option<PathBuf>, depth: usize, top: usize) -> Result<()> {
    if let Some(d) = dir {
        return folder(&d, depth, top);
    }
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    if tty {
        eprint!("{}", dim(" measuring…"));
    }
    let cat = ctx.and_then(|c| Catalog::load(c.catalog_path()).ok());
    let store = analyze(cat.as_ref());
    let mounts = mounts();
    let store_dev = std::fs::metadata("/nix/store").ok().map(|m| {
        use std::os::unix::fs::MetadataExt;
        m.dev()
    });
    let trees: Vec<(Mount, Node)> = mounts
        .into_iter()
        .map(|m| {
            let t = du_tree(
                &m.target,
                if m.target == home().parent().unwrap_or(Path::new("/home")) {
                    4
                } else {
                    3
                },
            );
            (m, t)
        })
        .collect();
    if tty {
        eprint!("\r\x1b[K");
    }
    let store = store.ok();

    // group mounts by disk
    type Disk = (String, String, Vec<(Mount, Node)>);
    let mut disks: Vec<Disk> = vec![];
    for (m, t) in trees {
        match disks.iter_mut().find(|d| d.0 == m.dev) {
            Some(d) => d.2.push((m, t)),
            None => disks.push((m.dev.clone(), m.source.clone(), vec![(m, t)])),
        }
    }
    let mut any_partial = false;
    for (_, source, parts) in &mut disks {
        let Some(sp) = space(&parts[0].0.target) else {
            continue;
        };
        let fstype = parts[0].0.fstype.clone();
        let dev_name = source.rsplit('/').next().unwrap_or(source).to_string();
        println!(
            "\n {}  {}  {}",
            bold(&dev_name),
            dim(&format!("{fstype} · {}", human_size(sp.size))),
            dim(&parts
                .iter()
                .map(|(m, _)| m.target.display().to_string())
                .collect::<Vec<_>>()
                .join("  "))
        );
        let bw = (width() - 40).clamp(20, 60);
        let color: fn(&str) -> String = if sp.used * 100 / sp.size.max(1) >= 90 {
            ui::red
        } else {
            cyan
        };
        println!(
            " {}  {} used ({})  ·  {} free",
            bar(sp.used as f64 / sp.size.max(1) as f64, bw, color),
            bold(&human_size(sp.used)),
            pct(sp.used, sp.size),
            human_size(sp.avail)
        );

        // one tree for the whole disk: each mount, the store grafted where it lives
        let mut root = Node {
            name: dev_name.clone(),
            ..Default::default()
        };
        for (m, t) in parts.iter() {
            let mut t = t.clone();
            any_partial |= t.partial;
            t.name = m.target.display().to_string();
            // the Nix store, measured by Nix
            let holds_store = store_dev.is_some_and(|d| {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata(&m.target)
                    .map(|x| x.dev() == d)
                    .unwrap_or(false)
            }) && Path::new("/nix/store").starts_with(&m.target);
            if holds_store && let Some(s) = &store {
                let rel = Path::new("/nix/store")
                    .strip_prefix(&m.target)
                    .unwrap_or(Path::new("nix/store"))
                    .to_path_buf();
                add_along(&mut t, &rel, s.total);
                let node = graft(&mut t, &rel);
                node.size = s.total;
                node.keep = true;
                node.note = "sizes from Nix (uncompressed)".into();
                node.children = store_nodes(s);
                // make sure the parents of the store exist and are kept
                let mut cur = &mut t;
                for comp in rel.components() {
                    let name = comp.as_os_str().to_string_lossy().into_owned();
                    let i = cur.children.iter().position(|c| c.name == name).unwrap();
                    cur = &mut cur.children[i];
                    cur.keep = true;
                }
            }
            t.keep = t.size > 0;
            root.size += t.size;
            root.children.push(t);
        }
        let other = sp.used.saturating_sub(root.size);
        if other * 100 > sp.used {
            root.children.push(Node {
                name: "not in any folder above".into(),
                size: other,
                note: "filesystem metadata, snapshots, unreadable folders".into(),
                paint: Some(dim),
                keep: true,
                ..Default::default()
            });
        }
        // depth: mount -> 3 levels; hide what is under 1% of the disk's used space
        let min = (sp.used / 100).max(64 << 20);
        let mut rows = Rows { lines: vec![] };
        flatten(&root, "", 5, min, 6, &mut rows);
        println!();
        let scale = root.size.max(sp.used);
        print_rows(&rows, scale, scale);
        if root.size > sp.used + sp.used / 10 {
            println!(
                " {}",
                dim(
                    "folders add up to more than the used space: the disk compresses (sizes here are before compression)"
                )
            );
        }
    }

    if let Some(s) = &store {
        profiles_table(s);
        biggest_apps(s, top);
    }
    println!();
    if any_partial {
        println!(
            " {}",
            dim("≥ = some folders couldn't be read; `sudo mx disk` measures them too")
        );
    }
    println!(
        " {}",
        dim(
            "frees = what removing it would free (after garbage collection) · mx disk <folder> for any folder"
        )
    );
    Ok(())
}

fn store_nodes(s: &StoreUse) -> Vec<Node> {
    let mut old_children: Vec<Node> = s
        .old
        .iter()
        .filter(|g| g.only > 0)
        .map(|g| Node {
            name: format!(
                "{}{}",
                g.label,
                if g.roots > 1 {
                    format!(" ({})", g.roots)
                } else {
                    String::new()
                }
            ),
            size: g.only,
            note: g.hint.unwrap_or("").to_string(),
            paint: Some(ui::yellow),
            keep: true,
            ..Default::default()
        })
        .collect();
    for (who, size) in &s.old_shared {
        old_children.push(Node {
            name: format!("shared: {who}"),
            size: *size,
            note: "freed once all of them are gone".into(),
            paint: Some(dim),
            ..Default::default()
        });
    }
    let old_total: u64 = old_children.iter().map(|n| n.size).sum();
    vec![
        Node {
            name: "this system".into(),
            size: s.system,
            note: "the running NixOS, without your apps".into(),
            paint: Some(cyan),
            keep: true,
            ..Default::default()
        },
        Node {
            name: "your apps".into(),
            size: s.apps,
            note: "by profile below".into(),
            paint: Some(ui::green),
            keep: true,
            ..Default::default()
        },
        Node {
            name: "older generations, other roots".into(),
            size: old_total,
            children: old_children,
            paint: Some(ui::yellow),
            keep: old_total > 0,
            ..Default::default()
        },
        Node {
            name: "garbage".into(),
            size: s.garbage,
            note: "nothing uses it: nix-store --gc".into(),
            paint: Some(ui::red),
            keep: s.garbage > 0,
            ..Default::default()
        },
    ]
}

fn profiles_table(s: &StoreUse) {
    let mut rows: Vec<(&String, &(u64, usize))> = s.profiles.iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.0));
    let max = rows
        .iter()
        .map(|r| r.1.0)
        .max()
        .unwrap_or(0)
        .max(s.profiles_shared);
    println!(
        "\n {}  {}",
        bold("apps by profile"),
        dim(&format!(
            "{} in the store for your apps",
            human_size(s.apps)
        ))
    );
    let mut t = ui::new_table(&["profile", "apps", "frees", "", "biggest"]);
    for (p, (size, count)) in rows {
        let mut apps: Vec<&AppUse> = s.apps_list.iter().filter(|a| &a.from == p).collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.frees));
        let biggest = apps
            .iter()
            .take(3)
            .filter(|a| a.frees > 0)
            .map(|a| format!("{} {}", a.name, dim(&human_size(a.frees))))
            .collect::<Vec<_>>()
            .join("  ");
        t.add_row(vec![
            comfy_table::Cell::new(p).add_attribute(comfy_table::Attribute::Bold),
            comfy_table::Cell::new(count).set_alignment(comfy_table::CellAlignment::Right),
            comfy_table::Cell::new(human_size(*size))
                .set_alignment(comfy_table::CellAlignment::Right),
            comfy_table::Cell::new(bar(*size as f64 / max.max(1) as f64, 16, ui::green)),
            comfy_table::Cell::new(biggest),
        ]);
    }
    if s.profiles_shared > 0 {
        t.add_row(vec![
            comfy_table::Cell::new(dim("shared")),
            comfy_table::Cell::new(""),
            comfy_table::Cell::new(dim(&human_size(s.profiles_shared)))
                .set_alignment(comfy_table::CellAlignment::Right),
            comfy_table::Cell::new(bar(s.profiles_shared as f64 / max.max(1) as f64, 16, dim)),
            comfy_table::Cell::new(dim(
                "libraries several profiles need; freed when none of them is left",
            )),
        ]);
    }
    println!("{t}");
}

fn biggest_apps(s: &StoreUse, top: usize) {
    let mut all: Vec<AppUse> = s
        .apps_list
        .iter()
        .map(|a| AppUse {
            name: a.name.clone(),
            from: a.from.clone(),
            frees: a.frees,
            closure: a.closure,
        })
        .collect();
    // outside the Nix store: flatpaks and loose AppImages
    let dirs = [
        PathBuf::from("/var/lib/flatpak/app"),
        home().join(".local/share/flatpak/app"),
    ];
    for (id, ..) in crate::flatpak::installed() {
        let size: u64 = dirs.iter().map(|d| du_size(&d.join(&id))).sum();
        if size > 0 && !all.iter().any(|a| a.name == crate::flatpak::short(&id)) {
            all.push(AppUse {
                name: crate::flatpak::short(&id),
                from: "flatpak".into(),
                frees: size,
                closure: None,
            });
        }
    }
    for l in crate::appimage::list() {
        let size = std::fs::metadata(&l.file).map(|m| m.len()).unwrap_or(0);
        all.push(AppUse {
            name: l.name.clone(),
            from: "AppImage".into(),
            frees: size,
            closure: None,
        });
    }
    all.sort_by_key(|a| std::cmp::Reverse(a.frees));
    let max = all.first().map(|a| a.frees).unwrap_or(0);
    println!("\n {}", bold("biggest apps"));
    let mut t = ui::new_table(&["app", "from", "frees", "", "with everything it uses"]);
    for a in all.iter().take(top) {
        t.add_row(vec![
            comfy_table::Cell::new(&a.name).add_attribute(comfy_table::Attribute::Bold),
            comfy_table::Cell::new(&a.from),
            comfy_table::Cell::new(human_size(a.frees))
                .set_alignment(comfy_table::CellAlignment::Right),
            comfy_table::Cell::new(bar(a.frees as f64 / max.max(1) as f64, 16, magenta)),
            comfy_table::Cell::new(
                a.closure
                    .map(|c| dim(&human_size(c)))
                    .unwrap_or_else(|| dim("—")),
            ),
        ]);
    }
    println!("{t}");
}

fn du_size(p: &Path) -> u64 {
    if !p.exists() {
        return 0;
    }
    capture(Command::new("du").args(["-sB1"]).arg(p))
        .ok()
        .and_then(|o| o.split_whitespace().next().and_then(|s| s.parse().ok()))
        .unwrap_or(0)
}

/// `mx disk <folder>`: just that folder, as a tree.
fn folder(dir: &Path, depth: usize, top: usize) -> Result<()> {
    let dir = std::fs::canonicalize(dir).with_context(|| format!("no folder {}", dir.display()))?;
    let mut t = du_tree(&dir, depth + 1);
    if t.size == 0 && t.children.is_empty() {
        anyhow::bail!("couldn't measure {}", dir.display());
    }
    let total = t.size;
    println!(
        "\n {}  {}{}",
        bold(&dir.display().to_string()),
        if t.partial { "≥" } else { "" },
        bold(&human_size(total))
    );
    t.keep = true;
    let mut rows = Rows { lines: vec![] };
    flatten(&t, "", depth, total / 200, top, &mut rows);
    print_rows(&rows, total, total);
    if t.partial {
        println!(" {}", dim("≥ = some folders couldn't be read"));
    }
    Ok(())
}

/// A group's name inside "shared: a + b".
fn short_label(label: &str) -> &str {
    match label {
        "older system generations" => "system generations",
        "older app profile generations" => "app profile generations",
        "build results (result links)" => "result links",
        "booted system (until reboot)" => "booted system",
        other => other,
    }
}

/// Under `sudo mx disk`, measure as root but look at the invoking user's home, app
/// profile and nixos-config. Called before anything reads $HOME (single-threaded).
pub fn use_sudo_user_home() {
    let Ok(user) = std::env::var("SUDO_USER") else {
        return;
    };
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let Some(dir) = passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.first() == Some(&user.as_str()))
            .then(|| f.get(5).map(|s| s.to_string()))
            .flatten()
    }) else {
        return;
    };
    // SAFETY: called first thing in main's `disk` branch, before any other thread exists
    unsafe { std::env::set_var("HOME", dir) };
}
