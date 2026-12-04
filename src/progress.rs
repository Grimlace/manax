//! A small box that shows what a nix build is doing (downloads, builds, current paths)
//! and redraws in place instead of scrolling. Reads nix's `--log-format internal-json`.
//! On failure the box goes away and nix's error is printed in full.
use crate::sys::human_size;
use crate::ui::{bold, dim, red};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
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

/// Lines inside the box that list what's running right now.
const ACTIVE_LINES: usize = 3;

struct Activity {
    kind: u64,
    name: String,
    phase: Option<String>,
}

#[derive(Default)]
struct State {
    active: BTreeMap<u64, Activity>,
    /// every activity seen: id -> type (kept after it stops)
    kinds: HashMap<u64, u64>,
    /// last Progress per activity: (done, expected, running)
    progress: HashMap<u64, (u64, u64, u64)>,
    /// per activity: activity type -> expected count
    expected: HashMap<u64, HashMap<u64, u64>>,
    finished: HashMap<u64, u64>,
    errors: Vec<String>,
    warnings: Vec<String>,
    log_tail: Vec<String>,
}

impl State {
    fn feed(&mut self, line: &str) {
        let Some(json) = line.strip_prefix("@nix ") else {
            // plain text on stderr (rare with internal-json): keep it for errors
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
                self.kinds.insert(id, kind);
                let field0 = v["fields"][0].as_str().unwrap_or("");
                let name = match kind {
                    BUILD | SUBSTITUTE | COPY_PATH if field0.starts_with("/nix/store/") => {
                        short(field0)
                    }
                    _ => v["text"].as_str().unwrap_or("").to_string(),
                };
                self.active.insert(
                    id,
                    Activity {
                        kind,
                        name,
                        phase: None,
                    },
                );
            }
            "stop" => {
                if let Some(a) = self.active.remove(&id) {
                    *self.finished.entry(a.kind).or_default() += 1;
                }
            }
            "result" => {
                let f = &v["fields"];
                match v["type"].as_u64().unwrap_or(0) {
                    RES_PROGRESS => {
                        let n = |i: usize| f[i].as_u64().unwrap_or(0);
                        self.progress.insert(id, (n(0), n(1), n(2)));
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
            .filter(|(id, _)| self.kinds.get(*id) == Some(&kind))
            .fold((0, 0), |(d, e), (_, p)| (d + p.0, e + p.1))
    }

    fn lines(&self, elapsed: Duration) -> Vec<String> {
        // CopyPaths / Builds report [done, expected] as counts; each download reports
        // its bytes, and Realise says how many bytes all downloads add up to.
        let downloads = self.sum(COPY_PATHS);
        let builds = self.sum(BUILDS);
        let got = self.sum(FILE_TRANSFER).0;
        let want = self.expected(FILE_TRANSFER);
        let mut parts = vec![];
        if downloads.1 > 0 {
            let mut s = format!("⇣ {}/{} downloaded", downloads.0, downloads.1);
            if want > 0 {
                s.push_str(&format!(" ({} / {})", human_size(got), human_size(want)));
            }
            parts.push(s);
        }
        if builds.1 > 0 {
            parts.push(format!("⚙ {}/{} built", builds.0, builds.1));
        }
        let mut out = vec![if parts.is_empty() {
            if self
                .active
                .values()
                .any(|a| matches!(a.kind, BUILD | SUBSTITUTE | COPY_PATH))
            {
                "working".to_string()
            } else {
                "evaluating the config".to_string()
            }
        } else {
            parts.join("   ")
        }];
        let mut now: Vec<String> = self
            .active
            .values()
            .filter_map(|a| match a.kind {
                BUILD => Some(match &a.phase {
                    Some(p) => format!("⚙ {}  {}", a.name, dim(p)),
                    None => format!("⚙ {}", a.name),
                }),
                SUBSTITUTE | COPY_PATH => Some(format!("⇣ {}", a.name)),
                _ => None,
            })
            .collect();
        now.dedup();
        let more = now.len().saturating_sub(ACTIVE_LINES);
        now.truncate(ACTIVE_LINES);
        if more > 0
            && let Some(last) = now.last_mut()
        {
            last.push_str(&dim(&format!("  +{more} more")));
        }
        now.resize(ACTIVE_LINES, String::new());
        out.extend(now);
        out[0] = format!("{}  {}", out[0], dim(&format!("{}s", elapsed.as_secs())));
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

fn cut(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    // lines that need cutting are plain names; drop color to cut safely
    let plain: String = {
        let mut out = String::new();
        let mut esc = false;
        for c in s.chars() {
            match (esc, c) {
                (false, '\x1b') => esc = true,
                (true, 'm') => esc = false,
                (true, _) => {}
                _ => out.push(c),
            }
        }
        out
    };
    let mut t: String = plain.chars().take(max.saturating_sub(1)).collect();
    t.push('…');
    t
}

fn draw(title: &str, lines: &[String], drawn: usize) -> usize {
    let cols = terminal_size::terminal_size()
        .map(|(w, _)| w.0 as usize)
        .unwrap_or(80);
    let inner = cols.saturating_sub(4).clamp(20, 76);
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
            " ".repeat(inner - width(&l)),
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

/// Run a `nix build ...` command with the progress box; returns its stdout.
/// Without a terminal it just runs it with nix's normal output.
pub fn nix_build(title: &str, cmd: &mut Command) -> Result<String> {
    if !std::io::stderr().is_terminal() {
        let out = cmd
            .stderr(Stdio::inherit())
            .output()
            .context("running nix")?;
        if !out.status.success() {
            bail!("nix build failed ({})", out.status);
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
    let mut st = State::default();
    let mut drawn = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => st.feed(&line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if last.elapsed() >= Duration::from_millis(100) {
            drawn = draw(title, &st.lines(start.elapsed()), drawn);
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
    Ok(stdout)
}
