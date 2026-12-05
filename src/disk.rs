//! `mx disk`: where the disk space goes.
//!
//! - every disk: used / free, as a bar
//! - a tree of what fills it, by folder. The Nix store is split by what keeps each path
//!   alive: this system, your apps, older generations and other GC roots, and garbage
//! - or, like dust, the biggest folders anywhere, however deep (`-l`)
//!
//! Store sizes come from Nix's database (uncompressed NAR sizes) and its GC roots, so no
//! store directory is ever walked. Folders are measured with `du`.
use crate::sys::{Running, apps_profile, capture, human_size, nix, pname_of_store_name};

use crate::ui::{self, bold, dim};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ---------- drawing ----------

const PARTIAL: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

/// A bar `width` cells wide, filled to `frac`, with 1/8-cell precision.
pub(crate) fn bar(frac: f64, width: usize, paint: fn(&str) -> String) -> String {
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

pub(crate) struct Store {
    names: Vec<String>,
    pub(crate) size: Vec<u64>,
    refs: Vec<Vec<u32>>,
    idx: HashMap<String, u32>,
}

impl Store {
    pub(crate) fn load() -> Result<Store> {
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

    pub(crate) fn find(&self, path: &str) -> Option<u32> {
        self.idx.get(base(path)).copied()
    }

    pub(crate) fn len(&self) -> usize {
        self.names.len()
    }

    /// Everything reachable from `roots` without entering `stop` paths, and not already
    /// in `seen` (which it marks).
    pub(crate) fn reach(
        &self,
        roots: &[u32],
        stop: &dyn Fn(u32) -> bool,
        seen: &mut [bool],
    ) -> Vec<u32> {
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

    pub(crate) fn sum<'a>(&self, it: impl IntoIterator<Item = &'a u32>) -> u64 {
        it.into_iter().map(|&p| self.size[p as usize]).sum()
    }
}

/// What a group of GC roots is, and how to let go of it.
fn root_group(link: &str) -> (&'static str, Option<&'static str>) {
    if link.contains("/profiles/system-") {
        ("older system generations", Some("mx clean"))
    } else if link.contains("/profiles/manax-") {
        ("older app profile generations", Some("mx clean"))
    } else if link.contains("/profiles/pkg") {
        ("old pkg profile", Some("mx clean"))
    } else if link.starts_with("/proc/")
        || link.starts_with("{censored}")
        || link.starts_with("{memory")
    {
        ("running programs", Some("freed once they exit"))
    } else if link.starts_with("/run/booted-system") {
        ("booted system (until reboot)", None)
    } else if link.contains("/.direnv/") {
        ("dev shells (direnv)", Some("mx clean (with --roots)"))
    } else if link
        .rsplit('/')
        .next()
        .is_some_and(|n| n == "result" || n.starts_with("result-"))
    {
        (
            "build results (result links)",
            Some("mx clean (with --roots)"),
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

struct StoreUse {
    total: u64,
    system: u64,
    apps: u64,
    old: Vec<OldGroup>,
    /// space several groups hold together: (who, size)
    old_shared: Vec<(String, u64)>,
    garbage: u64,
}

fn analyze() -> Result<StoreUse> {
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
    st.reach(&cur_roots, &|_| false, &mut in_current);
    for (_, rs) in &app_roots {
        st.reach(rs, &|_| false, &mut in_current);
    }

    // everything else alive: GC roots outside the current system
    let mut groups: Vec<(&'static str, Option<&'static str>, Vec<u32>, usize)> = vec![];
    for (link, target) in gc_roots() {
        let link = link.as_str();
        let Some(t) = st.find(&target) else { continue };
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
    paint: Option<Paint>,
    /// always shown, whatever its size
    keep: bool,
}

/// `du` over `dir` as a tree, `depth` levels deep (None: every level). The Nix store
/// is left out: its size comes from Nix instead.
fn du_tree(dir: &Path, depth: Option<usize>) -> Node {
    let mut cmd = Command::new("du");
    cmd.args(["-xB1", "--exclude=/nix/store"]);
    if let Some(d) = depth {
        cmd.arg(format!("--max-depth={d}"));
    }
    let out = cmd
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
    // one pass: every folder, then its children by parent (du lists children first)
    let entries: Vec<(PathBuf, u64)> = text
        .lines()
        .filter_map(|l| {
            let (s, p) = l.split_once('\t')?;
            Some((PathBuf::from(p), s.parse().unwrap_or(0)))
        })
        .collect();
    let index: HashMap<&Path, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, (p, _))| (p.as_path(), i))
        .collect();
    let mut kids: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, (p, _)) in entries.iter().enumerate() {
        if let Some(parent) = p.parent().and_then(|q| index.get(q))
            && *parent != i
        {
            kids.entry(*parent).or_default().push(i);
        }
    }
    fn build(i: usize, entries: &[(PathBuf, u64)], kids: &HashMap<usize, Vec<usize>>) -> Node {
        Node {
            name: entries[i]
                .0
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| entries[i].0.display().to_string()),
            size: entries[i].1,
            children: kids
                .get(&i)
                .map(|ks| ks.iter().map(|&k| build(k, entries, kids)).collect())
                .unwrap_or_default(),
            ..Default::default()
        }
    }
    let mut n = match index.get(dir) {
        Some(&root) => build(root, &entries, &kids),
        None => Node::default(),
    };
    n.name = dir.display().to_string();
    n.partial = partial;
    n
}

/// Make the nodes along `rel` exist (and always shown), add `size` to each, and return
/// the deepest one.
fn graft<'a>(root: &'a mut Node, rel: &Path, size: u64) -> &'a mut Node {
    root.size += size;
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
        cur.size += size;
        cur.keep = true;
    }
    cur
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

/// How much of a tree to show.
#[derive(Clone, Copy)]
pub enum Layout {
    /// Folder by folder: `depth` levels, at most `top` entries per folder, the rest
    /// summed as "N more"; entries under `min` bytes are summed too.
    Levels { depth: usize, top: usize },
    /// Like dust: the `lines` biggest entries anywhere in the tree, however deep.
    Largest { lines: usize },
}

/// Keep only the `lines` biggest nodes below `node`. A folder is never smaller than
/// what's inside it, so whatever is kept keeps its parents too.
fn prune_largest(node: &Node, lines: usize) -> Node {
    fn sizes(n: &Node, out: &mut Vec<u64>) {
        for c in &n.children {
            out.push(c.size);
            sizes(c, out);
        }
    }
    let mut all = vec![];
    sizes(node, &mut all);
    all.sort_unstable_by(|a, b| b.cmp(a));
    let cut = all
        .get(lines.saturating_sub(1))
        .copied()
        .unwrap_or(0)
        .max(1);
    fn prune(n: &Node, cut: u64) -> Node {
        Node {
            children: n
                .children
                .iter()
                .filter(|c| c.size >= cut)
                .map(|c| prune(c, cut))
                .collect(),
            ..n.clone()
        }
    }
    prune(node, cut)
}

/// Flatten the interesting part of a tree: children that are big enough (at least
/// `min` bytes, at most `top` per folder), one-child chains merged ("share/Steam").
fn flatten(node: &Node, prefix: &str, depth: usize, min: u64, top: usize, rows: &mut Vec<Row>) {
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
    if rest_n > 0 && rest >= min.max(1) {
        shown.push(Node {
            name: format!("{rest_n} more"),
            size: rest,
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
            && k.paint.is_none()
        {
            let c = k.children.remove(0);
            k = Node {
                name: format!("{}/{}", k.name, c.name),
                ..c
            };
        }
        let branch = if last { "└─ " } else { "├─ " };
        let name = format!("{prefix}{branch}{}", k.name);
        let level = (prefix.chars().count() / 3 + 1).min(255) as u8;
        rows.push((name, k.size, k.note.clone(), k.partial, k.paint, level));
        if depth > 1 {
            let next = format!("{prefix}{}", if last { "   " } else { "│  " });
            flatten(&k, &next, depth - 1, min, top, rows);
        }
    }
}

/// Show `node`'s children as a tree in the given layout.
fn show(node: &Node, layout: Layout, min: u64, scale: u64) {
    let mut rows = vec![];
    match layout {
        Layout::Levels { depth, top } => flatten(node, "", depth, min, top, &mut rows),
        Layout::Largest { lines } => {
            let pruned = prune_largest(node, lines);
            flatten(&pruned, "", usize::MAX, 0, usize::MAX, &mut rows);
        }
    }
    print_rows(&rows, scale);
}

fn print_rows(rows: &[Row], scale: u64) {
    let w = width();
    let name_w = rows
        .iter()
        .map(|r| r.0.chars().count())
        .max()
        .unwrap_or(10)
        .min(w.saturating_sub(44).max(24));
    let bar_w = (w.saturating_sub(name_w + 24)).clamp(10, 28);
    for (name, size, note, partial, paint, level) in rows {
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
        let color: Paint = paint.unwrap_or(match level {
            1 => cyan,
            2 => ui::green,
            _ => ui::yellow,
        });
        println!(
            " {}{label}{pad}  {:>9}  {}  {:>4}  {}",
            dim(tree),
            size_s,
            bar(*size as f64 / scale.max(1) as f64, bar_w, color),
            pct(*size, scale),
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

/// Default number of lines for the dust-like layout: about a screenful.
pub fn screen_lines() -> usize {
    terminal_size::terminal_size()
        .map(|(_, h)| h.0 as usize)
        .unwrap_or(40)
        .saturating_sub(10)
        .clamp(15, 60)
}

pub fn run(dir: Option<PathBuf>, layout: Layout) -> Result<()> {
    if let Some(d) = dir {
        return folder(&d, layout);
    }
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    if tty {
        eprint!("{}", dim(" measuring…"));
    }
    let store = analyze();
    let du_depth = match layout {
        Layout::Levels { depth, .. } => Some(depth + 1),
        Layout::Largest { .. } => None,
    };
    let store_dev = std::fs::metadata("/nix/store").ok().map(|m| {
        use std::os::unix::fs::MetadataExt;
        m.dev()
    });
    let trees: Vec<(Mount, Node)> = mounts()
        .into_iter()
        .map(|m| {
            let t = du_tree(&m.target, du_depth);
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
        let color: Paint = if sp.used * 100 / sp.size.max(1) >= 90 {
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
                let node = graft(&mut t, &rel, s.total);
                node.size = s.total;
                node.note = "sizes from Nix (uncompressed)".into();
                node.children = store_nodes(s);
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
        println!();
        let scale = root.size.max(sp.used);
        let layout = match layout {
            // mount, then `depth` levels below it
            Layout::Levels { depth, top } => Layout::Levels {
                depth: depth + 2,
                top,
            },
            l => l,
        };
        // hide what is under 1% of the disk's used space
        show(&root, layout, (sp.used / 100).max(64 << 20), scale);
        if root.size > sp.used + sp.used / 10 {
            println!(
                " {}",
                dim(
                    "folders add up to more than the used space: the disk compresses (sizes here are before compression)"
                )
            );
        }
    }
    println!();
    if any_partial {
        println!(
            " {}",
            dim("≥ = some folders couldn't be read; `sudo mx disk` measures them too")
        );
    }
    let other = match layout {
        Layout::Levels { .. } => "mx disk -l: the biggest folders, however deep",
        Layout::Largest { .. } => "mx disk: folder by folder",
    };
    println!(
        " {}",
        dim(&format!(
            "{other} · mx disk <folder> · mx clean frees old generations and garbage"
        ))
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
            note: "what only your apps need".into(),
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
            note: "nothing uses it: mx clean".into(),
            paint: Some(ui::red),
            keep: s.garbage > 0,
            ..Default::default()
        },
    ]
}

/// `mx disk <folder>`: just that folder, as a tree.
fn folder(dir: &Path, layout: Layout) -> Result<()> {
    let dir = std::fs::canonicalize(dir).with_context(|| format!("no folder {}", dir.display()))?;
    let du_depth = match layout {
        Layout::Levels { depth, .. } => Some(depth + 1),
        Layout::Largest { .. } => None,
    };
    let t = du_tree(&dir, du_depth);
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
    show(&t, layout, total / 200, total);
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

/// Every GC root: (the link that holds it, the store path it points at). Programs that
/// are running show up as /proc/... or {censored} links.
pub(crate) fn gc_roots() -> Vec<(String, String)> {
    capture(Command::new("nix-store").args(["--gc", "--print-roots"]))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(" -> ")?;
            Some((
                a.trim_matches('"').to_string(),
                b.trim_matches('"').to_string(),
            ))
        })
        .collect()
}
