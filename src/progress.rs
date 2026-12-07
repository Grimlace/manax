//! Progress boxes: what a long step is doing right now, redrawn in place instead of
//! scrolling, then cleared when it's done.
//!
//! - `nix_build`: any nix command. Reads `--log-format internal-json`: totals, download
//!   speed and time left, and one line per download (with its own bar) or build
//! - `command_box`: any other command (activation, garbage collection): its last
//!   output lines, plus network speed when it downloads
//! - `follow_unit`: a systemd unit running in the background (the flatpak installer)
//!
//! On failure the box goes away and the full error is printed.
use crate::sys::human_size;
use crate::ui::{bold, dim, green, red};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

// nix's activity / result type numbers (src/libutil/logging.hh)
const COPY_PATH: u64 = 100;
const FILE_TRANSFER: u64 = 101;
const COPY_PATHS: u64 = 103;
const BUILDS: u64 = 104;
const BUILD: u64 = 105;
const SUBSTITUTE: u64 = 108;
const RES_BUILD_LOG: u64 = 101;
const RES_SET_PHASE: u64 = 104;
const RES_PROGRESS: u64 = 105;
const RES_SET_EXPECTED: u64 = 106;

/// How many "running now" lines fit: up to 8, fewer on a short terminal.
fn item_lines() -> usize {
    terminal_size::terminal_size()
        .map(|(_, h)| (h.0 as usize).saturating_sub(12))
        .unwrap_or(8)
        .clamp(3, 8)
}

// ---------- speed ----------

/// Bytes per second over the last few seconds.
#[derive(Default)]
struct Rate {
    samples: VecDeque<(Instant, u64)>,
}

impl Rate {
    fn push(&mut self, now: Instant, total: u64) {
        self.samples.push_back((now, total));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(4))
        {
            self.samples.pop_front();
        }
    }
    fn per_sec(&self) -> Option<f64> {
        let (t0, b0) = self.samples.front()?;
        let (t1, b1) = self.samples.back()?;
        let secs = t1.duration_since(*t0).as_secs_f64();
        (secs >= 0.5).then(|| b1.saturating_sub(*b0) as f64 / secs)
    }
}

fn speed(bps: f64) -> String {
    format!("{}/s", human_size(bps as u64))
}

fn clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// Bytes this machine has received, for steps that don't report their own downloads.
/// A systemd unit with IP accounting counts just its own traffic.
fn net_received(unit: Option<&str>) -> Option<u64> {
    if let Some(u) = unit
        && let Ok(n) = unit_prop(u, "IPIngressBytes").parse::<u64>()
        && n != u64::MAX
    {
        return Some(n);
    }
    let text = std::fs::read_to_string("/proc/net/dev").ok()?;
    Some(
        text.lines()
            .skip(2)
            .filter_map(|l| {
                let (iface, rest) = l.split_once(':')?;
                (iface.trim() != "lo")
                    .then(|| rest.split_whitespace().next()?.parse::<u64>().ok())?
            })
            .sum(),
    )
}

// ---------- nix ----------

struct Activity {
    kind: u64,
    name: String,
    parent: u64,
    phase: Option<String>,
    start: Instant,
    /// builds: log lines so far, the last one, and progress the build printed itself
    lines: u64,
    last: Option<String>,
    told: Option<f64>,
}

/// How a package's last build went: log lines and seconds. Next time, these turn into
/// an estimate of how far along the build is.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Past {
    lines: u64,
    secs: u64,
}

fn history_path() -> std::path::PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crate::ctx::home().join(".cache"))
        .join("manax/builds.json")
}

fn load_history() -> HashMap<String, Past> {
    std::fs::read(history_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_history(learned: &[(String, Past)]) {
    if learned.is_empty() {
        return;
    }
    let mut h = load_history();
    for (name, p) in learned {
        h.insert(name.clone(), *p);
    }
    let path = history_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(&h) {
        let _ = std::fs::write(path, json);
    }
}

/// Progress a build prints itself: ninja/meson "[12/345] ...", CMake/make "[ 45%] ...".
fn told_progress(line: &str) -> Option<f64> {
    let inner = line
        .trim_start()
        .strip_prefix('[')?
        .split_once(']')?
        .0
        .trim();
    if let Some(p) = inner.strip_suffix('%') {
        return p.trim().parse::<f64>().ok().map(|p| p / 100.0);
    }
    let (a, b) = inner.split_once('/')?;
    let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    (b > 0.0).then_some(a / b)
}

/// "buildPhase" -> "build"
fn phase_name(p: &str) -> &str {
    p.strip_suffix("Phase").unwrap_or(p)
}

#[derive(Default)]
struct State {
    /// replaying a recorded log: the time the log says it is
    clock_at: Option<Instant>,
    /// builds that finished: name, how long
    finished: Vec<(String, Duration)>,
    /// what past builds took, and what this run's builds took (saved on success)
    history: HashMap<String, Past>,
    learned: Vec<(String, Past)>,
    active: BTreeMap<u64, Activity>,
    /// every activity seen: id -> (type, parent), kept after it stops
    seen: HashMap<u64, (u64, u64)>,
    /// names of activities that stopped, for transfers that outlive them
    names: HashMap<u64, String>,
    /// last Progress per activity: (done, expected)
    progress: HashMap<u64, (u64, u64)>,
    /// per activity: activity type -> expected count
    expected: HashMap<u64, HashMap<u64, u64>>,
    errors: Vec<String>,
    warnings: Vec<String>,
    log_tail: Vec<String>,
    rate: Rate,
}

impl State {
    fn now(&self) -> Instant {
        self.clock_at.unwrap_or_else(Instant::now)
    }

    fn feed(&mut self, line: &str) {
        let Some(json) = line.strip_prefix("@nix ") else {
            self.tail(line);
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(json) else {
            return;
        };
        let id = v["id"].as_u64().unwrap_or(0);
        match v["action"].as_str().unwrap_or("") {
            "start" => {
                let kind = v["type"].as_u64().unwrap_or(0);
                let parent = v["parent"].as_u64().unwrap_or(0);
                self.seen.insert(id, (kind, parent));
                let field0 = v["fields"][0].as_str().unwrap_or("");
                let name = match kind {
                    BUILD | SUBSTITUTE | COPY_PATH if field0.starts_with("/nix/store/") => {
                        short(field0)
                    }
                    FILE_TRANSFER => url_name(field0),
                    _ => v["text"].as_str().unwrap_or("").to_string(),
                };
                self.names.insert(id, name.clone());
                self.active.insert(
                    id,
                    Activity {
                        kind,
                        name,
                        parent,
                        phase: None,
                        start: self.now(),
                        lines: 0,
                        last: None,
                        told: None,
                    },
                );
            }
            "stop" => {
                if let Some(a) = self.active.get(&id)
                    && a.kind == BUILD
                {
                    let took = self.now().duration_since(a.start);
                    self.finished.push((a.name.clone(), took));
                    self.learned.push((
                        crate::sys::pname_of_store_name(&a.name),
                        Past {
                            lines: a.lines,
                            secs: took.as_secs(),
                        },
                    ));
                }
                // nix throttles progress, so a finished download often never reports
                // its last bytes
                if self.seen.get(&id).map(|s| s.0) == Some(FILE_TRANSFER)
                    && let Some(p) = self.progress.get_mut(&id)
                    && p.1 > 0
                {
                    p.0 = p.1;
                }
                self.active.remove(&id);
            }
            "result" => {
                let f = &v["fields"];
                match v["type"].as_u64().unwrap_or(0) {
                    RES_PROGRESS => {
                        let n = |i: usize| f[i].as_u64().unwrap_or(0);
                        self.progress.insert(id, (n(0), n(1)));
                    }
                    RES_SET_EXPECTED => {
                        let (t, n) = (f[0].as_u64().unwrap_or(0), f[1].as_u64().unwrap_or(0));
                        self.expected.entry(id).or_default().insert(t, n);
                    }
                    RES_SET_PHASE => {
                        if let Some(a) = self.active.get_mut(&id) {
                            a.phase = f[0].as_str().map(str::to_string);
                        }
                    }
                    RES_BUILD_LOG => {
                        if let Some(l) = f[0].as_str() {
                            if let Some(a) = self.active.get_mut(&id) {
                                a.lines += 1;
                                if let Some(p) = told_progress(l) {
                                    a.told = Some(p);
                                }
                                let plain = strip_ansi(l);
                                if !plain.trim().is_empty() {
                                    a.last = Some(plain.trim().to_string());
                                }
                            }
                            self.tail(l);
                        }
                    }
                    _ => {}
                }
            }
            "msg" => {
                let msg = v["msg"].as_str().unwrap_or("").to_string();
                match v["level"].as_u64().unwrap_or(9) {
                    0 => self.errors.push(msg),
                    1 if !msg.contains("is dirty") => self.warnings.push(msg),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn tail(&mut self, line: &str) {
        self.log_tail.push(line.to_string());
        if self.log_tail.len() > 30 {
            self.log_tail.remove(0);
        }
    }

    fn expected(&self, kind: u64) -> u64 {
        self.expected.values().filter_map(|m| m.get(&kind)).sum()
    }

    /// (done, expected) summed over activities of one type that report progress
    fn sum(&self, kind: u64) -> (u64, u64) {
        self.progress
            .iter()
            .filter(|(id, _)| self.seen.get(*id).map(|s| s.0) == Some(kind))
            .fold((0, 0), |(d, e), (_, p)| (d + p.0, e + p.1))
    }

    /// The store path a download belongs to: the nearest ancestor with a path name.
    fn owner_name(&self, mut id: u64) -> Option<String> {
        for _ in 0..6 {
            let (kind, parent) = *self.seen.get(&id)?;
            if matches!(kind, SUBSTITUTE | COPY_PATH | BUILD) {
                return self.names.get(&id).cloned();
            }
            id = parent;
        }
        None
    }

    /// How far along a build is: what it printed, else compared with its last build
    /// (log lines, or time). `true` = an estimate.
    fn build_frac(&self, a: &Activity) -> Option<(f64, bool)> {
        if let Some(t) = a.told {
            return Some((t.clamp(0.0, 1.0), false));
        }
        let past = self
            .history
            .get(&crate::sys::pname_of_store_name(&a.name))?;
        // time is the better guide: builds print most lines early (cargo lists every
        // crate, then spends minutes on the last one)
        let f = if past.secs >= 5 {
            self.now().duration_since(a.start).as_secs_f64() / past.secs as f64
        } else if past.lines >= 20 {
            a.lines as f64 / past.lines as f64
        } else {
            return None;
        };
        Some((f.min(0.99), true))
    }

    /// One build: name, bar (or a sliding block while nothing tells how far it is),
    /// percent, phase, time; then its last log line.
    fn build_lines(
        &self,
        a: &Activity,
        name_w: usize,
        bar_w: usize,
        with_log: bool,
    ) -> Vec<String> {
        let name = cut(&a.name, name_w);
        let pad = " ".repeat(name_w.saturating_sub(width(&name)));
        let took = self.now().duration_since(a.start);
        let (bar, pct) = match self.build_frac(a) {
            Some((f, est)) => (
                crate::disk::bar(f, bar_w, green),
                format!(
                    "{:>5}",
                    format!("{}{:.0}%", if est { "~" } else { "" }, f * 100.0)
                ),
            ),
            None => {
                // a 3-cell block bouncing back and forth
                let span = bar_w.saturating_sub(3).max(1);
                let step = (took.as_millis() / 150) as usize % (span * 2);
                let at = if step < span { step } else { span * 2 - step };
                let cells: String = (0..bar_w)
                    .map(|i| if i >= at && i < at + 3 { '█' } else { '·' })
                    .collect();
                (dim(&cells), "     ".into())
            }
        };
        let phase = a.phase.as_deref().map(phase_name).unwrap_or("");
        let mut out = vec![format!(
            "⚙ {name}{pad}  {bar} {pct}  {}",
            dim(format!("{phase} {}", clock(took.as_secs())).trim())
        )];
        if with_log && let Some(l) = &a.last {
            out.push(dim(&format!("  └ {l}")));
        }
        out
    }

    fn lines(&mut self, now: Instant, elapsed: Duration, bar_w: usize) -> Vec<String> {
        // CopyPaths / Builds report [done, expected] as counts; each download reports
        // its bytes, and Realise says how many bytes all downloads add up to.
        let paths = self.sum(COPY_PATHS);
        let builds = self.sum(BUILDS);
        let got = self.sum(FILE_TRANSFER).0;
        let want = self.expected(FILE_TRANSFER);
        self.rate.push(now, got);
        let bps = self.rate.per_sec();

        let mut head = vec![];
        if paths.1 > 0 || got > 0 {
            let mut s = String::from("⇣ ");
            if paths.1 > 0 {
                s.push_str(&format!("{}/{} paths · ", paths.0, paths.1));
            }
            s.push_str(&human_size(got));
            if want > got {
                s.push_str(&format!(" of {}", human_size(want)));
            }
            if let Some(b) = bps.filter(|b| *b > 1.0) {
                s.push_str(&format!(" · {}", green(&speed(b))));
                if want > got {
                    s.push_str(&dim(&format!(
                        " · ~{} left",
                        clock(((want - got) as f64 / b) as u64)
                    )));
                }
            }
            head.push(s);
        }
        if builds.1 > 0 {
            // finished builds plus how far the running ones are
            let running: f64 = self
                .active
                .values()
                .filter(|a| a.kind == BUILD)
                .filter_map(|a| self.build_frac(a).map(|f| f.0))
                .sum();
            let f = ((builds.0 as f64 + running) / builds.1 as f64).min(1.0);
            head.push(format!(
                "⚙ {}/{} built {}",
                builds.0,
                builds.1,
                crate::disk::bar(f, bar_w, green)
            ));
        }
        if head.is_empty() {
            head.push(
                if self
                    .active
                    .values()
                    .any(|a| matches!(a.kind, BUILD | SUBSTITUTE | COPY_PATH | FILE_TRANSFER))
                {
                    "working".into()
                } else {
                    "evaluating".into()
                },
            );
        }
        let mut out = vec![format!(
            "{}  {}",
            head.join("   "),
            dim(&clock(elapsed.as_secs()))
        )];

        // one line per download (with its bar) and per build
        // (left to download, name, what to show after it)
        let mut downloads: Vec<(u64, String, String)> = vec![];
        for (id, a) in &self.active {
            if a.kind != FILE_TRANSFER {
                continue;
            }
            let name = self.owner_name(a.parent).unwrap_or_else(|| a.name.clone());
            let (done, total) = self.progress.get(id).copied().unwrap_or((0, 0));
            let rest = if total > 0 {
                format!(
                    "{} {}",
                    crate::disk::bar(done as f64 / total as f64, bar_w, green),
                    dim(&format!("{} / {}", human_size(done), human_size(total)))
                )
            } else {
                dim(&human_size(done))
            };
            downloads.push((total.saturating_sub(done), name, rest));
        }
        // biggest remaining downloads first, bars lined up
        downloads.sort_by_key(|d| std::cmp::Reverse(d.0));
        let name_w = downloads
            .iter()
            .map(|d| d.1.chars().count())
            .max()
            .unwrap_or(0)
            .min(28);
        let mut lines: Vec<String> = downloads
            .iter()
            .map(|(_, name, rest)| {
                let name = cut(name, name_w);
                format!(
                    "⇣ {name}{}  {rest}",
                    " ".repeat(name_w.saturating_sub(width(&name)))
                )
            })
            .collect();
        // substitutions with a download in them are shown above
        let mut downloading = std::collections::HashSet::new();
        for (id, a) in &self.seen {
            if a.0 == FILE_TRANSFER && self.active.contains_key(id) {
                let mut p = a.1;
                for _ in 0..6 {
                    downloading.insert(p);
                    match self.seen.get(&p) {
                        Some((_, parent)) => p = *parent,
                        None => break,
                    }
                }
            }
        }
        // builds first (with their last log line while there's room), then the rest
        let builds_now: Vec<&Activity> = self.active.values().filter(|a| a.kind == BUILD).collect();
        let max = item_lines();
        let with_log = builds_now.len() * 2 <= max.saturating_sub(lines.len()).max(2);
        let build_w = builds_now
            .iter()
            .map(|a| a.name.chars().count())
            .max()
            .unwrap_or(0)
            .min(28);
        let mut items: Vec<String> = builds_now
            .iter()
            .flat_map(|a| self.build_lines(a, build_w, bar_w, with_log))
            .collect();
        items.append(&mut lines);
        for (id, a) in &self.active {
            // downloaded, now unpacking into the store (or waiting for a slot)
            if a.kind == SUBSTITUTE && !downloading.contains(id) {
                items.push(dim(&format!("⇣ {}  unpacking", a.name)))
            }
        }
        let more = items.len().saturating_sub(max);
        items.truncate(max);
        if more > 0
            && let Some(last) = items.last_mut()
        {
            last.push_str(&dim(&format!("  +{more} more")));
        }
        // what's done, newest first, in the room that's left
        let room = max.saturating_sub(items.len());
        for (name, took) in self.finished.iter().rev().take(room) {
            items.push(format!(
                "{} {}",
                green("✓"),
                dim(&format!("{name}  {}", clock(took.as_secs())))
            ));
        }
        out.extend(items);
        out
    }
}

/// "/nix/store/<hash>-heroic-2.15.2.drv" -> "heroic-2.15.2"
fn short(path: &str) -> String {
    let base = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".drv");
    let name = base.split_once('-').map(|(_, n)| n).unwrap_or(base);
    name.to_string()
}

/// "https://github.com/o/r/archive/abc.tar.gz" -> "github.com/…/abc.tar.gz"
fn url_name(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    let file = rest.rsplit('/').next().unwrap_or(rest);
    if host == file {
        host.to_string()
    } else {
        format!("{host}/…/{file}")
    }
}

// ---------- drawing ----------

/// Visible width, ignoring ANSI color codes.
fn width(s: &str) -> usize {
    let mut n = 0;
    let mut esc = false;
    for c in s.chars() {
        match (esc, c) {
            (false, '\x1b') => esc = true,
            (true, 'm') => esc = false,
            (true, _) => {}
            _ => n += 1,
        }
    }
    n
}

/// Cut to `max` visible characters, keeping colors (and closing them).
fn cut(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut n = 0;
    let mut esc = false;
    for c in s.chars() {
        if esc {
            out.push(c);
            esc = c != 'm';
            continue;
        }
        if c == '\x1b' {
            esc = true;
            out.push(c);
            continue;
        }
        if n + 1 >= max {
            break;
        }
        out.push(c);
        n += 1;
    }
    out.push_str("\x1b[0m…");
    out
}

fn inner_width() -> usize {
    terminal_size::terminal_size()
        .map(|(w, _)| w.0 as usize)
        .unwrap_or(80)
        .saturating_sub(4)
        .clamp(30, 96)
}

fn draw(title: &str, lines: &[String], drawn: usize) -> usize {
    let inner = inner_width();
    let mut out = String::new();
    if drawn > 0 {
        out.push_str(&format!("\x1b[{drawn}F\x1b[J"));
    }
    let head = format!("─ {} ", bold(title));
    out.push_str(&dim("╭"));
    out.push_str(&head);
    out.push_str(&dim(&"─".repeat((inner + 2).saturating_sub(width(&head)))));
    out.push_str(&dim("╮"));
    out.push('\n');
    for l in lines {
        let l = cut(l, inner);
        out.push_str(&format!(
            "{} {l}{} {}\n",
            dim("│"),
            " ".repeat(inner.saturating_sub(width(&l))),
            dim("│")
        ));
    }
    out.push_str(&dim(&format!("╰{}╯", "─".repeat(inner + 2))));
    out.push('\n');
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(out.as_bytes());
    let _ = err.flush();
    lines.len() + 2
}

fn clear(drawn: usize) {
    if drawn > 0 {
        eprint!("\x1b[{drawn}F\x1b[J");
    }
}

/// Run a nix command (`nix build`, `nix flake lock`, `nix store prefetch-file`, ...) with
/// the progress box; returns its stdout. Without a terminal it runs with nix's own output.
pub fn nix_build(title: &str, cmd: &mut Command) -> Result<String> {
    if !std::io::stderr().is_terminal() {
        let out = cmd
            .stderr(Stdio::inherit())
            .output()
            .context("running nix")?;
        if !out.status.success() {
            bail!("{title} failed ({})", out.status);
        }
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let mut child = cmd
        .args(["--log-format", "internal-json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running nix")?;
    let stderr = child.stderr.take().context("no stderr")?;
    let mut stdout = child.stdout.take().context("no stdout")?;
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let start = Instant::now();
    let mut st = State {
        history: load_history(),
        ..Default::default()
    };
    let mut drawn = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    let bar_w = (inner_width() / 5).clamp(8, 16);
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => st.feed(&line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // short steps (a cached eval) don't flash a box
        if start.elapsed() >= Duration::from_millis(300)
            && last.elapsed() >= Duration::from_millis(100)
        {
            let lines = st.lines(Instant::now(), start.elapsed(), bar_w);
            drawn = draw(title, &lines, drawn);
            last = Instant::now();
        }
    }
    let status = child.wait().context("waiting for nix")?;
    let stdout = out_thread.join().unwrap_or_default();
    clear(drawn);
    for w in &st.warnings {
        eprintln!("{}", dim(w));
    }
    if !status.success() {
        if st.errors.is_empty() {
            for l in &st.log_tail {
                eprintln!("{l}");
            }
        }
        for e in &st.errors {
            eprintln!("{e}");
        }
        bail!("{} failed", red(title));
    }
    // only successful builds teach how long a build takes
    save_history(&st.learned);
    Ok(stdout)
}

// ---------- other commands ----------

/// Options for `command_box`.
#[derive(Default)]
pub struct Watch {
    /// show network download speed (the step downloads, but doesn't say how much)
    pub net: bool,
    /// a header from all output so far, e.g. "deleted 1204 paths"
    pub summary: Option<fn(&[String]) -> String>,
}

/// Run any command with a box showing its last lines (stdout and stderr). Returns all
/// of its output. On failure the box goes away and the output is printed.
pub fn command_box(title: &str, cmd: &mut Command, watch: Watch) -> Result<String> {
    if !std::io::stderr().is_terminal() {
        let out = cmd.output().with_context(|| format!("running {title}"))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            eprint!("{text}");
            bail!("{title} failed ({})", out.status);
        }
        return Ok(text);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {title}"))?;
    let (tx, rx) = mpsc::channel::<String>();
    for stream in [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let start = Instant::now();
    let net0 = net_received(None);
    let mut rate = Rate::default();
    let mut log: Vec<String> = vec![];
    let mut drawn = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => log.push(l),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if start.elapsed() < Duration::from_millis(300)
            || last.elapsed() < Duration::from_millis(150)
        {
            continue;
        }
        let mut head = watch.summary.map(|f| f(&log)).unwrap_or_default();
        if watch.net
            && let (Some(a), Some(b)) = (net0, net_received(None))
        {
            rate.push(Instant::now(), b);
            if !head.is_empty() {
                head.push_str("   ");
            }
            head.push_str(&format!("⇣ {}", human_size(b.saturating_sub(a))));
            if let Some(bps) = rate.per_sec() {
                head.push_str(&format!(" · {}", green(&speed(bps))));
            }
        }
        let mut lines = vec![
            format!("{head}  {}", dim(&clock(start.elapsed().as_secs())))
                .trim_start()
                .to_string(),
        ];
        let tail: Vec<&String> = log.iter().filter(|l| !l.trim().is_empty()).collect();
        lines.extend(
            tail.iter()
                .skip(tail.len().saturating_sub(item_lines().min(4)))
                .map(|l| dim(l.trim())),
        );
        drawn = draw(title, &lines, drawn);
        last = Instant::now();
    }
    let status = child.wait()?;
    clear(drawn);
    if !status.success() {
        for l in log.iter().skip(log.len().saturating_sub(30)) {
            eprintln!("{l}");
        }
        bail!("{} failed", red(title));
    }
    Ok(log.join("\n"))
}

// ---------- background units ----------

fn unit_prop(unit: &str, prop: &str) -> String {
    Command::new("systemctl")
        .args(["show", "-p", prop, "--value", unit])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Wait for a systemd unit that activation started in the background (the flatpak
/// installer), showing what it installs, how much it downloaded and how fast. Ok(false)
/// if it wasn't running.
pub fn follow_unit(title: &str, unit: &str) -> Result<bool> {
    let running = |s: &str| s == "active" || s == "activating" || s == "reloading";
    if !running(&unit_prop(unit, "ActiveState")) {
        return Ok(false);
    }
    let invocation = unit_prop(unit, "InvocationID");
    let mut journal = Command::new("journalctl")
        .args(["-f", "-o", "cat", "--no-pager"])
        .arg(format!("_SYSTEMD_INVOCATION_ID={invocation}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok();
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(out) = journal.as_mut().and_then(|j| j.stdout.take()) {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let tty = std::io::stderr().is_terminal();
    if !tty {
        eprintln!("{title}…");
    }
    let start = Instant::now();
    // the unit's own traffic when systemd counts it, else the whole machine's
    let own =
        net_received(Some(unit)).is_some_and(|n| n > 0) && unit_prop(unit, "IPAccounting") == "yes";
    let net = |_: ()| net_received(if own { Some(unit) } else { None });
    let net0 = if own { Some(0) } else { net(()) };
    let mut rate = Rate::default();
    let mut log: Vec<String> = vec![];
    let mut drawn = 0;
    loop {
        while let Ok(l) = rx.try_recv() {
            let l = l.trim().trim_start_matches("system: ").to_string();
            if !l.is_empty() {
                log.push(l);
            }
        }
        if !running(&unit_prop(unit, "ActiveState")) {
            break;
        }
        if tty {
            let installed: Vec<&String> =
                log.iter().filter(|l| l.starts_with("Installed ")).collect();
            let now = log
                .iter()
                .rev()
                .find(|l| l.starts_with("Installing "))
                .filter(|l| {
                    let what = l.trim_start_matches("Installing ");
                    !installed
                        .iter()
                        .any(|i| i.contains(what.split('/').nth(1).unwrap_or(what)))
                });
            let mut head = format!("✓ {} installed", installed.len());
            if let (Some(a), Some(b)) = (net0, net(())) {
                rate.push(Instant::now(), b);
                head.push_str(&format!("   ⇣ {}", human_size(b.saturating_sub(a))));
                if let Some(bps) = rate.per_sec() {
                    head.push_str(&format!(" · {}", green(&speed(bps))));
                }
            }
            if unit_prop(unit, "SubState") == "auto-restart" {
                head.push_str(&red("  failed, retrying"));
            }
            head.push_str(&format!("  {}", dim(&clock(start.elapsed().as_secs()))));
            let mut lines = vec![head];
            lines.push(match now {
                Some(l) => format!("⇣ {}", l.trim_start_matches("Installing ")),
                None => dim("starting…"),
            });
            for l in installed.iter().rev().take(item_lines().min(4)) {
                lines.push(dim(&format!(
                    "✓ {}",
                    l.trim_start_matches("Installed ")
                        .trim_end_matches(" from flathub")
                )));
            }
            lines.push(dim("keeps going in the background if you stop this"));
            drawn = draw(title, &lines, drawn);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if tty {
        clear(drawn);
    }
    if let Some(mut j) = journal {
        let _ = j.kill();
        let _ = j.wait();
    }
    if unit_prop(unit, "Result") != "success" {
        for l in log.iter().rev().take(12).rev() {
            eprintln!("  {l}");
        }
        bail!("{unit} failed (journalctl -u {unit})");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_progress_lines() {
        assert_eq!(
            told_progress("[12/48] Building CXX object foo.o"),
            Some(0.25)
        );
        assert_eq!(told_progress("[ 45%] Linking C executable bar"), Some(0.45));
        assert_eq!(told_progress("[100%] Built target x"), Some(1.0));
        assert_eq!(told_progress("[INFO] nothing"), None);
        assert_eq!(told_progress("Compiling serde v1"), None);
        assert_eq!(
            strip_ansi("\x1b[1m\x1b[32m   Compiling\x1b[0m serde v1"),
            "   Compiling serde v1"
        );
        assert_eq!(phase_name("buildPhase"), "build");
    }

    /// Replays a recorded `nix build --log-format internal-json` (lines prefixed with
    /// "<unix secs>\t") and prints the box every few seconds:
    /// MANAX_REPLAY=log cargo test replay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn replay() {
        let path = std::env::var("MANAX_REPLAY").expect("MANAX_REPLAY");
        let text = std::fs::read_to_string(path).unwrap();
        let every: f64 = std::env::var("MANAX_REPLAY_EVERY")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(2.0);
        // twice: as a first build, then with what the first one taught
        let mut history = HashMap::new();
        for title in ["first build", "built before"] {
            let base = Instant::now();
            let mut st = State {
                history: history.clone(),
                ..Default::default()
            };
            let mut t0 = None;
            let mut next = 0.0;
            for l in text.lines() {
                let (t, line) = l.split_once('\t').unwrap();
                let t: f64 = t.parse().unwrap();
                let rel = t - *t0.get_or_insert(t);
                st.clock_at = Some(base + Duration::from_secs_f64(rel));
                st.feed(line);
                if rel >= next {
                    let at = base + Duration::from_secs_f64(rel);
                    let lines = st.lines(at, Duration::from_secs_f64(rel), 12);
                    draw(title, &lines, 0);
                    next += every;
                }
            }
            let lines = st.lines(Instant::now(), Duration::ZERO, 12);
            draw(&format!("{title}: end"), &lines, 0);
            history = st.learned.into_iter().collect();
        }
    }
}

#[cfg(test)]
mod pty_tests {
    use super::*;

    /// script -qc 'cargo test command_box_demo -- --ignored --nocapture' /dev/null
    #[test]
    #[ignore]
    fn command_box_demo() {
        let out = command_box(
            "collecting garbage",
            Command::new("sh").args([
                "-c",
                "for i in 1 2 3 4 5 6 7 8; do echo \"deleting '/nix/store/abc$i-thing'\"; sleep 0.4; done; echo 8 store paths deleted, 1.0 MiB freed",
            ]),
            Watch {
                net: true,
                summary: Some(|log| {
                    format!("✗ {} deleted", log.iter().filter(|l| l.starts_with("deleting")).count())
                }),
            },
        )
        .unwrap();
        println!("returned {} lines", out.lines().count());
    }
}

/// A log line without its color codes.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ ... final byte in @..~
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}
