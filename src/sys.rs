//! Running commands, and reading what the current system was built with.
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

/// Run with the terminal attached (output streams to the user).
pub fn run(cmd: &mut Command) -> Result<()> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd.status().with_context(|| format!("running {name}"))?;
    if !status.success() {
        bail!("{name} failed ({status})");
    }
    Ok(())
}

/// Run quietly and return stdout; stderr is included in the error.
pub fn capture(cmd: &mut Command) -> Result<String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {name}"))?;
    if !out.status.success() {
        bail!(
            "{name} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn have(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

pub fn git(repo: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(repo);
    c
}

pub fn nix() -> Command {
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"]);
    c
}

// ---------- /etc/manax/state.json, written by nix/module.nix ----------

#[derive(Deserialize, Default)]
pub struct Running {
    #[serde(default)]
    pub apps: HashMap<String, RunApp>,
    /// false when the running system wasn't built with manax's module yet
    #[serde(skip)]
    pub known: bool,
}

#[derive(Deserialize, Clone)]
pub struct RunApp {
    pub path: Option<String>,
    pub pname: Option<String>,
    pub version: Option<String>,
    #[serde(default, rename = "match")]
    pub matches: Vec<String>,
}

impl Running {
    /// What's live: the running system's part (its etc/manax/state.json) plus the app profile's part.
    /// MANAX_STATE=file:file overrides both (for testing).
    pub fn load() -> Running {
        let files: Vec<String> = match std::env::var("MANAX_STATE") {
            Ok(v) => v.split(':').map(String::from).collect(),
            Err(_) => vec![
                "/run/current-system/etc/manax/state.json".into(),
                apps_profile()
                    .join("share/manax/state.json")
                    .display()
                    .to_string(),
            ],
        };
        let mut all = Running::default();
        for f in files {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            if let Ok(r) = serde_json::from_str::<Running>(&text) {
                all.known = true;
                all.apps.extend(r.apps);
            }
        }
        all
    }

    pub fn has(&self, app: &str) -> bool {
        self.apps.contains_key(app)
    }
}

/// The Nix profile holding ordinary apps (on PATH via the NixOS module).
pub fn apps_profile() -> std::path::PathBuf {
    crate::ctx::home().join(".local/state/nix/profiles/manax")
}

/// The system generation that's running now.
pub fn current_system() -> Option<std::path::PathBuf> {
    std::fs::read_link("/run/current-system").ok()
}

/// Closure size (the app plus everything it needs) for each store path.
pub fn closure_sizes(paths: &[String]) -> HashMap<String, u64> {
    let mut sizes = HashMap::new();
    if paths.is_empty() {
        return sizes;
    }
    let Ok(out) = capture(
        nix()
            .args(["path-info", "-S", "--json", "--json-format", "2"])
            .args(paths),
    ) else {
        return sizes;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&out) else {
        return sizes;
    };
    // format 2: {"info": {"<hash>-<name>": {...}}}; older: {"/nix/store/...": {...}}
    let map = json.get("info").unwrap_or(&json);
    if let Some(obj) = map.as_object() {
        for (k, v) in obj {
            if let Some(n) = v.get("closureSize").and_then(|n| n.as_u64()) {
                let base = k.rsplit('/').next().unwrap_or(k);
                sizes.insert(format!("/nix/store/{base}"), n);
            }
        }
    }
    sizes
}

pub fn human_size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{v:.0} {}", units[i])
    }
}

/// "nautilus-49.1" -> "nautilus", "obs-studio-32.0.1" -> "obs-studio"
pub fn pname_of_store_name(name: &str) -> String {
    let mut parts = Vec::new();
    for part in name.split('-') {
        if part.chars().next().is_some_and(|c| c.is_ascii_digit()) && !parts.is_empty() {
            break;
        }
        parts.push(part);
    }
    parts.join("-")
}

/// "/nix/store/<hash>-<name>/share/..." -> ("/nix/store/<hash>-<name>", "<name>")
pub fn store_root(path: &Path) -> Option<(String, String)> {
    let s = path.to_str()?;
    let rest = s.strip_prefix("/nix/store/")?;
    let base = rest.split('/').next()?;
    let name = base.split_once('-')?.1;
    Some((format!("/nix/store/{base}"), name.to_string()))
}

/// Ask for the sudo password now (with the terminal), so commands run later in a
/// progress box (no terminal input) don't need it.
pub fn sudo_auth() -> Result<()> {
    run(Command::new("sudo").arg("-v"))
}
