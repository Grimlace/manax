//! Terminal output: colors, the profile overview and per-profile tables.
use crate::files::{Catalog, HostCfg};
use crate::scan::Stray;
use crate::sys::{self, Running};
use comfy_table::{
    Attribute, Cell, Color, ContentArrangement, Table, presets::UTF8_FULL_CONDENSED,
};
use std::io::IsTerminal;
use std::sync::OnceLock;

fn color_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal())
}

fn paint(code: &str, s: &str) -> String {
    if color_on() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn blue(s: &str) -> String {
    paint("1;34", s)
}

pub fn step(msg: &str) {
    println!("{} {msg}", blue("==>"));
}
pub fn note(msg: &str) {
    println!("{} {msg}", dim("·"));
}
pub fn warn(msg: &str) {
    eprintln!("{} {msg}", yellow("warning:"));
}

/// Installed / not installed, and whether the running system already matches the config.
#[derive(Clone, Copy, PartialEq)]
pub enum Status {
    Installed,
    NotInstalled,
    WillInstall,
    WillRemove,
}

impl Status {
    pub fn of(cat: &Catalog, host: &HostCfg, running: &Running, app: &str) -> Status {
        let wanted = host.wants(cat, app);
        if !running.known {
            return if wanted {
                Status::Installed
            } else {
                Status::NotInstalled
            };
        }
        match (wanted, running.has(app)) {
            (true, true) => Status::Installed,
            (false, false) => Status::NotInstalled,
            (true, false) => Status::WillInstall,
            (false, true) => Status::WillRemove,
        }
    }
    pub fn icon(self) -> String {
        match self {
            Status::Installed => green("●"),
            Status::NotInstalled => red("✗"),
            Status::WillInstall => yellow("↑"),
            Status::WillRemove => yellow("↓"),
        }
    }
    pub fn installed(self) -> bool {
        matches!(self, Status::Installed | Status::WillRemove)
    }
    fn color(self) -> Color {
        match self {
            Status::Installed => Color::Green,
            Status::NotInstalled => Color::Red,
            _ => Color::Yellow,
        }
    }
}

fn width() -> usize {
    terminal_size::terminal_size()
        .map(|(w, _)| w.0 as usize)
        .unwrap_or(100)
        .clamp(40, 160)
}

const MAX_LINES: usize = 3;

/// `pkg list`: every profile with its apps, each marked installed or not.
pub fn overview(
    cat: &Catalog,
    host: &HostCfg,
    running: &Running,
    strays: &[Stray],
    only_installed: bool,
) {
    let w = width();
    type Group = (String, Option<bool>, Option<String>, Vec<String>);
    let mut groups: Vec<Group> = cat
        .profiles()
        .into_iter()
        .map(|p| {
            let on = host.profile_on(&p);
            let desc = cat.description(&p);
            let apps = cat.profile_apps(&p);
            (p, Some(on), desc, apps)
        })
        .collect();
    groups.push((
        "no-profile".into(),
        None,
        Some("apps not in any profile".into()),
        cat.unprofiled(),
    ));

    for (name, on, desc, apps) in &groups {
        let items: Vec<(Status, &String)> = apps
            .iter()
            .map(|a| (Status::of(cat, host, running, a), a))
            .filter(|(s, _)| !only_installed || s.installed())
            .collect();
        let is_noprof = on.is_none();
        let empty = if is_noprof {
            items.is_empty() && strays.is_empty()
        } else {
            only_installed && items.is_empty()
        };
        if empty {
            continue;
        }
        let n_inst = items.iter().filter(|(s, _)| s.installed()).count();
        let state = match on {
            Some(true) => green("on "),
            Some(false) => dim("off"),
            None => yellow("⚠  "),
        };
        let count = if is_noprof {
            format!("{}", items.len() + strays.len())
        } else {
            format!("{n_inst}/{}", apps.len())
        };
        let title = bold(&format!("{name:<12}"));
        let desc = dim(desc.as_deref().unwrap_or(""));
        println!(" {title} {state} {count:>5}  {desc}");

        let mut cells: Vec<(usize, String)> = items
            .iter()
            .map(|(s, a)| (a.chars().count() + 2, format!("{} {a}", s.icon())))
            .collect();
        if is_noprof {
            for s in strays {
                cells.push((
                    s.name.chars().count() + 2,
                    format!("{} {}", yellow("⚠"), s.name),
                ));
            }
        }
        print_wrapped(&cells, w, name);
        if is_noprof && !strays.is_empty() {
            println!(
                "   {}",
                dim(
                    "⚠ = installed outside pkg; `pkg list none` for details, `pkg add <app> -p <profile>` to adopt"
                )
            );
        }
        println!();
    }
    let pending = if running.known {
        "  ↑ installs on rebuild  ↓ removed on rebuild"
    } else {
        ""
    };
    println!(
        " {}",
        dim(&format!(
            "● installed  ✗ not installed{pending}   ·  pkg list <profile> for details"
        ))
    );
}

fn print_wrapped(cells: &[(usize, String)], width: usize, profile: &str) {
    const INDENT: usize = 3;
    const GAP: usize = 3;
    let mut lines: Vec<String> = vec![String::new()];
    let mut col = INDENT;
    let mut shown = 0;
    for (len, text) in cells {
        let need = if col == INDENT { *len } else { GAP + len };
        if col + need > width {
            if lines.len() == MAX_LINES {
                break;
            }
            lines.push(String::new());
            col = INDENT;
        }
        let line = lines.last_mut().unwrap();
        if col != INDENT {
            line.push_str(&" ".repeat(GAP));
            col += GAP;
        }
        line.push_str(text);
        col += len;
        shown += 1;
    }
    let hidden = cells.len() - shown;
    if hidden > 0 {
        let more = dim(&format!("… +{hidden} more (pkg list {profile})"));
        lines.push(more);
    }
    for l in lines.iter().filter(|l| !l.is_empty()) {
        println!("{}{l}", " ".repeat(INDENT));
    }
}

/// `pkg list <profile>`: one row per app.
pub fn profile_table(
    cat: &Catalog,
    host: &HostCfg,
    running: &Running,
    apps: &[String],
    only_installed: bool,
) {
    let paths: Vec<String> = apps
        .iter()
        .filter_map(|a| running.apps.get(a)?.path.clone())
        .collect();
    let sizes = sys::closure_sizes(&paths);

    let mut t = new_table(&["", "app", "source", "from", "version", "size"]);
    for a in apps {
        let st = Status::of(cat, host, running, a);
        if only_installed && !st.installed() {
            continue;
        }
        let spec = cat.spec(a);
        let run = running.apps.get(a);
        let version = run
            .and_then(|r| r.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "—".into());
        let size = run
            .and_then(|r| r.path.as_ref())
            .and_then(|p| sizes.get(p))
            .map(|n| sys::human_size(*n))
            .unwrap_or_else(|| "—".into());
        t.add_row(vec![
            status_cell(st),
            Cell::new(a).add_attribute(Attribute::Bold),
            Cell::new(&spec.source),
            Cell::new(truncate(&spec.origin(a), 40)),
            Cell::new(version),
            Cell::new(size),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("size = app plus everything it needs (shared with other apps)")
    );
}

pub fn status_cell(st: Status) -> Cell {
    Cell::new(match st {
        Status::Installed => "●",
        Status::NotInstalled => "✗",
        Status::WillInstall => "↑",
        Status::WillRemove => "↓",
    })
    .fg(st.color())
}

pub fn strays_table(strays: &[Stray]) {
    if strays.is_empty() {
        println!(" nothing installed outside pkg");
        return;
    }
    let mut t = new_table(&["", "name", "where", "details"]);
    for s in strays {
        t.add_row(vec![
            Cell::new("⚠").fg(Color::Yellow),
            Cell::new(&s.name).add_attribute(Attribute::Bold),
            Cell::new(&s.kind),
            Cell::new(truncate(&s.detail, 60)),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("adopt one: pkg add <app> -p <profile>   ·   hide it: pkg ignore <name>")
    );
}

pub fn new_table(header: &[&str]) -> Table {
    let mut t = Table::new();
    t.load_preset(UTF8_FULL_CONDENSED)
        .apply_modifier(comfy_table::modifiers::UTF8_ROUND_CORNERS)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_width(width() as u16)
        .set_header(
            header
                .iter()
                .map(|h| Cell::new(h).add_attribute(Attribute::Bold)),
        );
    // Short columns keep their width; only the last one wraps.
    let n = header.len();
    for (i, col) in t.column_iter_mut().enumerate() {
        if i + 1 < n {
            col.set_constraint(comfy_table::ColumnConstraint::ContentWidth);
        }
    }
    if !color_on() {
        t.force_no_tty();
    }
    t
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}
