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

pub(crate) fn width() -> usize {
    terminal_size::terminal_size()
        .map(|(w, _)| w.0 as usize)
        .unwrap_or(100)
        .clamp(40, 160)
}

const MAX_LINES: usize = 3;

/// `mx list`: one table row per profile, every app marked installed or not.
pub fn overview(
    cat: &Catalog,
    host: &HostCfg,
    running: &Running,
    strays: &[Stray],
    only_installed: bool,
) {
    struct Row {
        name: String,
        state: String,
        count: String,
        desc: String,
        cells: Vec<(usize, String)>,
        link: String,
    }
    let mut rows: Vec<Row> = Vec::new();
    for p in cat.profiles() {
        let apps = cat.profile_apps(&p);
        let items: Vec<(Status, String)> = apps
            .iter()
            .map(|a| (Status::of(cat, host, running, a), a.clone()))
            .filter(|(s, _)| !only_installed || s.installed())
            .collect();
        if only_installed && items.is_empty() {
            continue;
        }
        let n = items.iter().filter(|(s, _)| s.installed()).count();
        rows.push(Row {
            state: if host.profile_on(&p) {
                green("on")
            } else {
                dim("off")
            },
            count: format!("{n}/{}", apps.len()),
            desc: cat.description(&p).unwrap_or_default(),
            cells: items
                .iter()
                .map(|(s, a)| (a.chars().count() + 2, format!("{} {a}", s.icon())))
                .collect(),
            link: p.clone(),
            name: p,
        });
    }
    // Apps in no profile: catalog apps without one, and things installed outside manax.
    let loose: Vec<(Status, String)> = cat
        .unprofiled()
        .into_iter()
        .map(|a| (Status::of(cat, host, running, &a), a))
        .filter(|(s, _)| !only_installed || s.installed())
        .collect();
    if !loose.is_empty() {
        rows.push(Row {
            name: "no-profile".into(),
            state: yellow("—"),
            count: format!("{}", loose.len()),
            desc: "in the catalog, not in any profile".into(),
            cells: loose
                .iter()
                .map(|(s, a)| (a.chars().count() + 2, format!("{} {a}", s.icon())))
                .collect(),
            link: "none".into(),
        });
    }
    // Everything installed some other way, so `mx list` shows all of it.
    type Group<'a> = (&'a str, &'a str, String, fn(&Stray) -> bool);
    let groups: [Group; 3] = [
        (
            "appimages",
            "~/AppImages, in your app launcher",
            green("●"),
            |s| s.kind == "appimage",
        ),
        (
            "flatpak",
            "installed by hand, not in the config",
            yellow("⚠"),
            |s| s.kind == "flatpak",
        ),
        (
            "other",
            "installed outside manax (system modules, nix profile, loose files)",
            yellow("⚠"),
            |s| s.kind != "appimage" && s.kind != "flatpak",
        ),
    ];
    for (name, desc, icon, test) in groups {
        let items: Vec<&Stray> = strays.iter().filter(|s| test(s)).collect();
        if items.is_empty() {
            continue;
        }
        rows.push(Row {
            name: name.into(),
            state: dim("—"),
            count: format!("{}", items.len()),
            desc: desc.into(),
            cells: items
                .iter()
                .map(|s| (s.name.chars().count() + 2, format!("{icon} {}", s.name)))
                .collect(),
            link: "none".into(),
        });
    }

    // Size the apps column to what's left of the terminal, and wrap it ourselves so long
    // profiles can be cut to MAX_LINES with a pointer to `mx list <profile>`.
    let name_w = rows.iter().map(|r| r.name.len()).max().unwrap_or(7).max(7);
    let fixed = name_w + 3 + "installed".len() + 13; // + padding and borders
    let apps_w = width().saturating_sub(fixed).max(24);

    let mut t = Table::new();
    t.load_preset(comfy_table::presets::UTF8_FULL)
        .apply_modifier(comfy_table::modifiers::UTF8_ROUND_CORNERS)
        .set_content_arrangement(ContentArrangement::Disabled)
        .set_header(
            ["profile", "", "installed", "apps"]
                .map(|h| Cell::new(h).add_attribute(Attribute::Bold)),
        );
    if !color_on() {
        t.force_no_tty();
    }
    for r in &rows {
        let mut lines = vec![dim(&truncate(&r.desc, apps_w))];
        lines.extend(wrap(&r.cells, apps_w, &r.link));
        t.add_row(vec![
            Cell::new(bold(&r.name)),
            Cell::new(&r.state),
            Cell::new(&r.count).set_alignment(comfy_table::CellAlignment::Right),
            Cell::new(lines.join("\n")),
        ]);
    }
    println!("{t}");
    let pending = if running.known {
        "  ↑ installs on rebuild  ↓ removed on rebuild"
    } else {
        ""
    };
    println!(
        " {}",
        dim(&format!(
            "● installed  ✗ not installed  ⚠ not in the config{pending}\n mx list <profile> for details  ·  mx remove <name> works on everything"
        ))
    );
}

/// Lay out "● app" items in lines of at most `width` columns, cut after MAX_LINES.
fn wrap(cells: &[(usize, String)], width: usize, profile: &str) -> Vec<String> {
    const GAP: usize = 3;
    let mut lines: Vec<String> = vec![String::new()];
    let mut col = 0;
    let mut shown = 0;
    for (len, text) in cells {
        let need = if col == 0 { *len } else { GAP + len };
        if col + need > width && col > 0 {
            if lines.len() == MAX_LINES {
                break;
            }
            lines.push(String::new());
            col = 0;
        }
        let line = lines.last_mut().unwrap();
        if col > 0 {
            line.push_str(&" ".repeat(GAP));
            col += GAP;
        }
        line.push_str(text);
        col += len;
        shown += 1;
    }
    let hidden = cells.len() - shown;
    if hidden > 0 {
        lines.push(dim(&format!("… +{hidden} more: mx list {profile}")));
    }
    lines.retain(|l| !l.is_empty());
    lines
}

/// `mx info`: two-column table.
pub fn kv_table(title: &str, rows: &[(&str, String)]) {
    let mut t = Table::new();
    t.load_preset(UTF8_FULL_CONDENSED)
        .apply_modifier(comfy_table::modifiers::UTF8_ROUND_CORNERS)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_width(width() as u16)
        .set_header(vec![
            Cell::new(""),
            Cell::new(title).add_attribute(Attribute::Bold),
        ]);
    if !color_on() {
        t.force_no_tty();
    }
    for (k, v) in rows {
        t.add_row(vec![Cell::new(dim(k)), Cell::new(v)]);
    }
    if let Some(c) = t.column_mut(0) {
        c.set_constraint(comfy_table::ColumnConstraint::ContentWidth);
    }
    println!("{t}");
}

/// `mx list <profile>`: one row per app.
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
        println!(" nothing installed outside manax");
        return;
    }
    let mut t = new_table(&["", "name", "where", "details"]);
    for s in strays {
        t.add_row(vec![
            if s.kind == "appimage" {
                Cell::new("●").fg(Color::Green)
            } else {
                Cell::new("⚠").fg(Color::Yellow)
            },
            Cell::new(&s.name).add_attribute(Attribute::Bold),
            Cell::new(&s.kind),
            Cell::new(truncate(&s.detail, 60)),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("adopt one: mx add <app> -p <profile>   ·   hide it: mx ignore <name>")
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

/// Ask which of several options to use: a numbered table, then a prompt.
/// `multi`: several numbers ("1 3") or `a` for all. Empty input or `q` cancels.
/// Without a terminal it can't ask, so it fails and lists the options.
pub fn pick(
    question: &str,
    header: &[&str],
    rows: &[Vec<String>],
    multi: bool,
) -> anyhow::Result<Vec<usize>> {
    use std::io::{BufRead, IsTerminal, Write};
    if rows.len() == 1 {
        return Ok(vec![0]);
    }
    let mut cols = vec!["#"];
    cols.extend_from_slice(header);
    let mut t = new_table(&cols);
    for (i, r) in rows.iter().enumerate() {
        let mut cells = vec![Cell::new(i + 1).fg(Color::Cyan)];
        cells.extend(r.iter().enumerate().map(|(j, c)| {
            let cell = Cell::new(c);
            if j == 0 {
                cell.add_attribute(Attribute::Bold)
            } else {
                cell
            }
        }));
        t.add_row(cells);
    }
    println!("{t}");
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("{question}: several match, and there's no terminal to ask in");
    }
    let hint = if multi {
        "numbers (e.g. 1 3), a = all, Enter = cancel"
    } else {
        "number, Enter = cancel"
    };
    loop {
        print!("{} {} ", bold(question), dim(&format!("[{hint}]")));
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        let line = line.trim().to_lowercase();
        if line.is_empty() || line == "q" {
            anyhow::bail!("cancelled");
        }
        if multi && (line == "a" || line == "all") {
            return Ok((0..rows.len()).collect());
        }
        let nums: Result<Vec<usize>, _> = line
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<usize>())
            .collect();
        match nums {
            Ok(n)
                if !n.is_empty()
                    && n.iter().all(|&x| (1..=rows.len()).contains(&x))
                    && (multi || n.len() == 1) =>
            {
                let mut n: Vec<usize> = n.into_iter().map(|x| x - 1).collect();
                n.dedup();
                return Ok(n);
            }
            _ => println!("{}", red(&format!("pick between 1 and {}", rows.len()))),
        }
    }
}

/// Is there someone to ask (stdin is a terminal)?
pub fn interactive() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal()
}

/// A line of text; Enter cancels. Fails without a terminal.
pub fn ask_line(question: &str) -> anyhow::Result<String> {
    use std::io::{BufRead, Write};
    if !interactive() {
        anyhow::bail!("{question}: no terminal to ask in");
    }
    print!("{} {} ", bold(question), dim("[Enter = cancel]"));
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let line = line.trim().to_string();
    if line.is_empty() {
        anyhow::bail!("cancelled");
    }
    Ok(line)
}

/// y/N question; no terminal = no.
pub fn confirm(question: &str, default_yes: bool) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return false;
    }
    print!(
        "{} {} ",
        bold(question),
        dim(if default_yes { "[Y/n]" } else { "[y/N]" })
    );
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    match line.trim().to_lowercase().as_str() {
        "" => default_yes,
        s => s.starts_with('y'),
    }
}
