//! manax as an app of its own: its version in `mx list` / `mx info manax`, and
//! `mx remove manax`, which takes manax out of nixos-config. It either keeps every app it
//! managed (written to a plain NixOS module per host) or removes them too.
//!
//! flake.nix marks manax's three parts so they can be cut out exactly:
//!   # manax:begin input   ...   # manax:end input
//!   # manax:begin module  ...   # manax:end module
//!   # manax:begin output  ...   # manax:end output
use crate::ctx::Ctx;
use crate::files::{Catalog, HostCfg, Spec};
use crate::sys::{capture, git, nix};
use crate::ui::{self, bold, dim, green, note, step, warn};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

pub const NAME: &str = "manax";

/// "0.1.0 · 6ab661d (2026-12-04)": the program, and the input nixos-config locks.
pub fn version(ctx: &Ctx) -> String {
    let mut v = env!("CARGO_PKG_VERSION").to_string();
    if let Some((rev, date)) = locked(ctx) {
        v.push_str(&format!(" · {rev} ({date})"));
    }
    v
}

fn lock_node(ctx: &Ctx) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(ctx.repo.join("flake.lock")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let node = v["nodes"]["root"]["inputs"][NAME].as_str()?.to_string();
    Some(v["nodes"][node].clone())
}

fn locked(ctx: &Ctx) -> Option<(String, String)> {
    let n = lock_node(ctx)?;
    let rev: String = n["locked"]["rev"].as_str()?.chars().take(7).collect();
    let secs = n["locked"]["lastModified"].as_i64().unwrap_or(0);
    let date = capture(std::process::Command::new("date").args([
        "-u",
        "-d",
        &format!("@{secs}"),
        "+%Y-%m-%d",
    ]))
    .map(|s| s.trim().to_string())
    .unwrap_or_default();
    Some((rev, date))
}

pub fn info(ctx: &Ctx) {
    let from = lock_node(ctx)
        .map(|n| {
            let o = &n["original"];
            match o["type"].as_str().unwrap_or("") {
                "github" => format!(
                    "github:{}/{}",
                    o["owner"].as_str().unwrap_or(""),
                    o["repo"].as_str().unwrap_or("")
                ),
                "path" => format!("path:{}", o["path"].as_str().unwrap_or("")),
                _ => o["url"].as_str().unwrap_or("").to_string(),
            }
        })
        .unwrap_or_else(|| "?".into());
    ui::kv_table(
        NAME,
        &[
            (
                "status",
                format!("{} installed (this tool)", ui::green("●")),
            ),
            ("version", version(ctx)),
            ("from", format!("flake input `{NAME}`: {from}")),
            ("goes into", "the system, with its NixOS module".into()),
            ("update", format!("mx update {NAME}")),
            (
                "remove",
                format!("mx remove {NAME}  (asks whether to keep your apps)"),
            ),
        ],
    );
}

// ---------- flake.nix blocks ----------

/// Lines [begin, end] (inclusive, marker lines included) of `# manax:begin <tag>`.
fn block(lines: &[String], tag: &str) -> Option<(usize, usize)> {
    let b = lines
        .iter()
        .position(|l| l.trim() == format!("# manax:begin {tag}"))?;
    let e = lines
        .iter()
        .skip(b)
        .position(|l| l.trim() == format!("# manax:end {tag}"))?
        + b;
    Some((b, e))
}

/// A name usable in a Nix attribute path, quoted when needed.
fn attr(seg: &str) -> String {
    let ok = seg
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-'".contains(c));
    if ok {
        seg.to_string()
    } else {
        format!("\"{seg}\"")
    }
}

fn nix_str(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace("${", "\\${")
    )
}

/// The apps one host installs, as a plain NixOS module.
fn apps_module(cat: &Catalog, host: &HostCfg, flatpak_module: bool) -> (String, usize) {
    let mut pkgs: Vec<String> = vec![];
    let mut options: Vec<String> = vec![];
    let mut flatpaks: Vec<String> = vec![];
    let mut imports: Vec<String> = vec![];
    let mut custom = false;
    let apps: Vec<String> = cat
        .all_apps()
        .into_iter()
        .filter(|a| host.wants(cat, a))
        .collect();
    for app in &apps {
        let s: Spec = cat.spec(app);
        match s.source.as_str() {
            "nixpkgs" => {
                let a = s.attr.clone().unwrap_or_else(|| app.clone());
                pkgs.push(format!("pkgs.{}", a.split('.').map(attr).collect::<Vec<_>>().join(".")));
            }
            "flake" => pkgs.push(format!(
                "inputs.{}.packages.${{pkgs.stdenv.hostPlatform.system}}.{}",
                attr(s.input.as_deref().unwrap_or(app)),
                attr(s.package.as_deref().unwrap_or("default"))
            )),
            "appimage" => pkgs.push(format!(
                "(pkgs.appimageTools.wrapType2 {{ pname = {}; version = {}; src = pkgs.fetchurl {{ url = {}; hash = {}; }}; }})",
                nix_str(app),
                nix_str(s.version.as_deref().unwrap_or("0")),
                nix_str(s.url.as_deref().unwrap_or("")),
                nix_str(s.hash.as_deref().unwrap_or(""))
            )),
            "custom" => {
                custom = true;
                pkgs.push(format!("(callCustom ../../packages/custom/{app}.nix)"));
            }
            "nixos" => {
                if let Some(m) = &s.module {
                    imports.push(format!(
                        "inputs.{}.nixosModules.{}",
                        attr(s.input.as_deref().unwrap_or(app)),
                        attr(m)
                    ));
                }
                let lines = s.enable.iter().map(|o| format!("  {o} = true;")).chain(
                    s.settings
                        .iter()
                        .map(|(o, v)| format!("  {} = {};", o.split('.').map(attr).collect::<Vec<_>>().join("."), nix_value(v))),
                );
                for line in lines {
                    if !options.contains(&line) {
                        options.push(line);
                    }
                }
            }
            "flatpak" => flatpaks.push(nix_str(s.id.as_deref().unwrap_or(app))),
            _ => {}
        }
    }
    let mut out = String::from(
        "# The apps manax managed for this machine, as a plain NixOS module.\n\
         # Written by `mx remove manax`; edit it like any other module.\n\
         { pkgs, lib, inputs, ... }:\n",
    );
    if custom {
        out.push_str(
            "let\n  # packages/custom/*.nix: nixpkgs style (callPackage) or { pkgs, lib, inputs, ... }:\n  \
             callCustom = file:\n    let f = import file; args = builtins.functionArgs f;\n    \
             in if args ? pkgs then f { inherit pkgs lib inputs; }\n       \
             else pkgs.callPackage f (lib.optionalAttrs (args ? inputs) { inherit inputs; });\nin\n",
        );
    }
    out.push_str("{\n");
    if !imports.is_empty() {
        out.push_str(&format!("  imports = [ {} ];\n\n", imports.join(" ")));
    }
    out.push_str("  environment.systemPackages = [\n");
    for p in &pkgs {
        out.push_str(&format!("    {p}\n"));
    }
    out.push_str("  ];\n");
    if !options.is_empty() {
        out.push('\n');
        out.push_str(&options.join("\n"));
        out.push('\n');
    }
    if !flatpaks.is_empty() {
        let prefix = if flatpak_module {
            ""
        } else {
            "# (needs nix-flatpak's NixOS module) "
        };
        out.push_str(&format!("\n  {prefix}services.flatpak.enable = true;\n"));
        out.push_str(&format!(
            "  {prefix}services.flatpak.packages = [ {} ];\n",
            flatpaks.join(" ")
        ));
    }
    out.push_str("}\n");
    (out, apps.len())
}

// ---------- removal ----------

struct Snapshot(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Snapshot {
    fn keep(&mut self, p: &Path) {
        if !self.0.iter().any(|(x, _)| x == p) {
            self.0.push((p.to_path_buf(), std::fs::read(p).ok()));
        }
    }
    fn restore(&self, ctx: &Ctx) {
        for (p, old) in &self.0 {
            match old {
                Some(b) => {
                    let _ = std::fs::create_dir_all(p.parent().unwrap());
                    let _ = std::fs::write(p, b);
                }
                None => {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        let _ = capture(git(&ctx.repo).args(["add", "-A", "--"]).args(self.paths()));
    }
    fn paths(&self) -> Vec<PathBuf> {
        self.0.iter().map(|(p, _)| p.clone()).collect()
    }
}

pub fn remove(ctx: &Ctx) -> Result<()> {
    let flake_path = ctx.repo.join("flake.nix");
    let text = std::fs::read_to_string(&flake_path)?;
    let lines: Vec<String> = text.lines().map(String::from).collect();
    let tags = ["input", "module", "output"];
    let missing: Vec<&str> = tags
        .iter()
        .copied()
        .filter(|t| block(&lines, t).is_none())
        .collect();
    if !missing.is_empty() {
        bail!(
            "flake.nix doesn't mark manax's parts ({}). Put `# manax:begin <part>` / `# manax:end <part>` \
             comment lines around the manax input, the `manax.lib.module` line(s) and the `manaxApps` output, \
             then run this again",
            missing.join(", ")
        );
    }
    if !ui::interactive() {
        bail!("removing manax asks what to do with your apps; run it in a terminal");
    }

    // Hosts and what each installs
    let cat = Catalog::load(ctx.catalog_path())?;
    let mut hosts: Vec<(String, HostCfg)> = vec![];
    for e in std::fs::read_dir(ctx.repo.join("hosts"))?.flatten() {
        let p = e.path().join("packages.toml");
        if p.exists() {
            hosts.push((
                e.file_name().to_string_lossy().into_owned(),
                HostCfg::load(p)?,
            ));
        }
    }
    hosts.sort_by(|a, b| a.0.cmp(&b.0));
    let counts: Vec<String> = hosts
        .iter()
        .map(|(h, cfg)| {
            format!(
                "{h}: {}",
                cat.all_apps().iter().filter(|a| cfg.wants(&cat, a)).count()
            )
        })
        .collect();

    let choice = ui::pick(
        &format!(
            "remove manax: what about the apps it manages ({})?",
            counts.join(", ")
        ),
        &["choice", "what happens"],
        &[
            vec![
                "keep them".into(),
                "each host gets hosts/<host>/apps.nix: a plain NixOS module with its apps".into(),
            ],
            vec![
                "remove them too".into(),
                "every app manax installed is uninstalled".into(),
            ],
        ],
        false,
    )?[0];
    let keep = choice == 0;

    // The module block names the host folder: host = ./hosts/${name}/packages.toml;
    let (mb, me) = block(&lines, "module").unwrap();
    let module_text = lines[mb..=me].join("\n");
    let host_dir = module_text
        .lines()
        .find_map(|l| {
            let v = l
                .trim()
                .strip_prefix("host")?
                .trim_start()
                .strip_prefix('=')?;
            let v = v.trim().trim_end_matches(';').trim();
            v.strip_suffix("/packages.toml").map(String::from)
        })
        .filter(|s| !s.is_empty())
        .context(
            "couldn't find `host = <dir>/packages.toml` inside the manax:begin module block",
        )?;
    let indent: String = lines[mb]
        .chars()
        .take_while(|c| c.is_whitespace())
        .collect();

    // New flake.nix: blocks out (module block replaced by the per-host apps.nix when keeping)
    let mut new_lines: Vec<String> = vec![];
    let (ib, ie) = block(&lines, "input").unwrap();
    let (ob, oe) = block(&lines, "output").unwrap();
    for (i, l) in lines.iter().enumerate() {
        if i == mb && keep {
            new_lines.push(format!(
                "{indent}{host_dir}/apps.nix   # apps manax used to manage"
            ));
        }
        let inside = (ib..=ie).contains(&i) || (mb..=me).contains(&i) || (ob..=oe).contains(&i);
        if inside || l.contains("manax:inputs") {
            // no blank line left hanging where a block was
            let next = lines.get(i + 1).map(|n| n.trim()).unwrap_or("");
            let last_of_cut = [ie, me, oe].contains(&i) || !inside;
            if last_of_cut
                && new_lines.last().is_some_and(|p| p.trim().is_empty())
                && (next.is_empty() || next.starts_with('}'))
            {
                new_lines.pop();
            }
            continue;
        }
        new_lines.push(l.clone());
    }
    let mut new_text = new_lines.join("\n") + "\n";
    // `outputs = { nixpkgs, manax, ... }`: drop the argument
    for pat in [", manax", "manax, "] {
        if let Some(pos) = new_text.find("outputs") {
            let end = new_text[pos..].find(':').map(|e| pos + e).unwrap_or(pos);
            let head = new_text[pos..end].replacen(pat, "", 1);
            new_text.replace_range(pos..end, &head);
        }
    }

    // The plan
    let old_dir = ctx.repo.join("packages/manax.old");
    println!("\n {}", bold("plan"));
    println!("  · flake.nix: remove manax's input, module and manaxApps output");
    if keep {
        for (h, _) in &hosts {
            println!("  · write hosts/{h}/apps.nix with that host's apps");
        }
    } else {
        println!("  · {}", ui::red("uninstall every app manax installed"));
    }
    println!(
        "  · move catalog.toml and hosts/*/packages.toml to packages/manax.old/ (to come back later)"
    );
    println!(
        "  · rebuild the system (sudo), commit, then delete the app profile and the skill links"
    );
    println!(
        "  {}",
        dim("one commit: `git revert` + a rebuild brings manax back")
    );
    if !ui::confirm("go ahead?", false) {
        bail!("cancelled");
    }

    // Apply
    let mut snap = Snapshot(vec![]);
    let flake_has_flatpak = text.contains("nix-flatpak");
    let result = (|| -> Result<()> {
        snap.keep(&flake_path);
        snap.keep(&ctx.repo.join("flake.lock"));
        std::fs::write(&flake_path, &new_text)?;
        if keep {
            for (h, cfg) in &hosts {
                let (module, n) = apps_module(&cat, cfg, flake_has_flatpak);
                let p = ctx.repo.join("hosts").join(h).join("apps.nix");
                snap.keep(&p);
                std::fs::write(&p, module)?;
                note(&format!("hosts/{h}/apps.nix: {n} apps"));
            }
        }
        std::fs::create_dir_all(old_dir.join("hosts"))?;
        let moves: Vec<(PathBuf, PathBuf)> =
            std::iter::once((ctx.catalog_path(), old_dir.join("catalog.toml")))
                .chain(hosts.iter().map(|(h, _)| {
                    (
                        ctx.repo.join("hosts").join(h).join("packages.toml"),
                        old_dir.join("hosts").join(format!("{h}.toml")),
                    )
                }))
                .collect();
        for (from, to) in &moves {
            snap.keep(from);
            snap.keep(to);
            std::fs::rename(from, to)?;
        }
        capture(git(&ctx.repo).args(["add", "-A", "--"]).args(snap.paths()))?;
        step("updating flake.lock");
        crate::progress::nix_build(
            "locking flake inputs",
            nix().args(["flake", "lock"]).arg(&ctx.repo),
        )?;
        capture(git(&ctx.repo).args(["add", "--", "flake.lock"]))?;
        if ctx.no_apply {
            return Ok(());
        }
        crate::ops::rebuild_system(ctx, crate::cli::Mode::Switch)
    })();
    if let Err(e) = result {
        snap.restore(ctx);
        bail!("{e:#}\nnothing changed: flake.nix and the manax files were put back");
    }
    if ctx.no_apply {
        println!(
            "{} staged, not applied (-n). Apply: sudo nixos-rebuild switch --flake {}, then commit",
            green("✓"),
            ctx.repo.display()
        );
        return Ok(());
    }
    capture(git(&ctx.repo).args(["add", "-A", "--"]).args(snap.paths()))?;
    let msg = if keep {
        "manax: remove manax (apps kept in hosts/*/apps.nix)"
    } else {
        "manax: remove manax and its apps"
    };
    capture(
        git(&ctx.repo)
            .args(["commit", "-q", "-m", msg, "--"])
            .args(snap.paths()),
    )?;
    note(&format!("committed: {msg}"));

    // Leftovers outside the repo
    let profile = crate::sys::apps_profile();
    if let Some(dir) = profile.parent() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n == "manax" || (n.starts_with("manax-") && n.ends_with("-link")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = crate::skill::uninstall();
    println!("{} manax is removed", green("✓"));
    if keep {
        println!("  your apps now come from hosts/<host>/apps.nix (system packages)");
    }
    warn("log out and back in once: your session still lists the old app profile");
    println!(
        "  {}",
        dim(
            "AppImages in ~/AppImages and their launcher entries stay; nothing moves new downloads anymore"
        )
    );
    Ok(())
}

/// A TOML value written as Nix.
fn nix_value(v: &toml_edit::Value) -> String {
    use toml_edit::Value as V;
    match v {
        V::String(s) => nix_str(s.value()),
        V::Integer(i) => i.value().to_string(),
        V::Float(f) => f.value().to_string(),
        V::Boolean(b) => b.value().to_string(),
        V::Datetime(d) => nix_str(&d.value().to_string()),
        V::Array(a) => format!(
            "[ {} ]",
            a.iter().map(nix_value).collect::<Vec<_>>().join(" ")
        ),
        V::InlineTable(t) => format!(
            "{{ {} }}",
            t.iter()
                .map(|(k, v)| format!("{} = {};", attr(k), nix_value(v)))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_module_keeps_modules_and_settings() {
        let dir = std::env::temp_dir().join(format!("manax-itself-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("catalog.toml"),
            "[profiles.desktop]\napps = [\"dux-shell\"]\n\n[apps.dux-shell]\nsource = \"nixos\"\ninput = \"dms\"\nmodule = \"dank-material-shell\"\nenable = [\"programs.dank-material-shell.enable\"]\n\n[apps.dux-shell.settings]\n\"programs.dank-material-shell.systemd.target\" = \"niri.service\"\n\"programs.dank-material-shell.plugins\" = { a = true }\n",
        )
        .unwrap();
        std::fs::write(dir.join("host.toml"), "profiles = [\"desktop\"]\n").unwrap();
        let cat = Catalog::load(dir.join("catalog.toml")).unwrap();
        let host = HostCfg::load(dir.join("host.toml")).unwrap();
        let (nix, n) = apps_module(&cat, &host, false);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(n, 1);
        assert!(
            nix.contains("imports = [ inputs.dms.nixosModules.dank-material-shell ];"),
            "{nix}"
        );
        assert!(
            nix.contains("programs.dank-material-shell.enable = true;"),
            "{nix}"
        );
        assert!(
            nix.contains("programs.dank-material-shell.systemd.target = \"niri.service\";"),
            "{nix}"
        );
        assert!(
            nix.contains("programs.dank-material-shell.plugins = { a = true; };"),
            "{nix}"
        );
    }
}
