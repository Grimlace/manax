//! The commands. Changing ones go through a Session: edit files -> rebuild -> commit on
//! success, or put every file back if the rebuild fails, so config and system always agree.
use crate::cli::{AddArgs, Mode};
use crate::ctx::Ctx;
use crate::files::{Catalog, HostCfg, Spec};
use crate::progress;
use crate::scan;
use crate::sys::{self, Running, capture, git, nix, run};
use crate::ui::{self, Status, bold, dim, green, note, step, warn};
use anyhow::{Context, Result, bail};
use comfy_table::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Session<'a> {
    ctx: &'a Ctx,
    pub cat: Catalog,
    pub host: HostCfg,
    /// other files this change touches (flake.nix, flake.lock), with their old contents
    others: Vec<(PathBuf, Option<Vec<u8>>)>,
    msgs: Vec<String>,
    rebuild: bool,
}

impl<'a> Session<'a> {
    pub fn open(ctx: &'a Ctx) -> Result<Self> {
        Ok(Session {
            ctx,
            cat: Catalog::load(ctx.catalog_path())?,
            host: HostCfg::load(ctx.host_path())?,
            others: vec![],
            msgs: vec![],
            rebuild: true,
        })
    }

    pub(crate) fn msg(&mut self, m: impl Into<String>) {
        self.msgs.push(m.into());
    }

    pub(crate) fn touch(&mut self, path: PathBuf) {
        if !self.others.iter().any(|(p, _)| *p == path) {
            let old = std::fs::read(&path).ok();
            self.others.push((path, old));
        }
    }

    pub(crate) fn restore(&self) {
        let _ = self.cat.0.restore();
        let _ = self.host.0.restore();
        for (p, old) in &self.others {
            match old {
                Some(bytes) => {
                    let _ = std::fs::write(p, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }

    /// Save, rebuild, commit. On a failed rebuild every file goes back to how it was.
    pub fn finish(self) -> Result<()> {
        let mut files: Vec<PathBuf> = vec![];
        if self.cat.0.save()? {
            files.push(self.cat.0.path.clone());
        }
        if self.host.0.save()? {
            files.push(self.host.0.path.clone());
        }
        for (p, old) in &self.others {
            if std::fs::read(p).ok() != *old {
                files.push(p.clone());
            }
        }
        if files.is_empty() {
            note("nothing to change");
            return Ok(());
        }
        // A flake only sees files git knows about.
        let rel: Vec<&Path> = files.iter().map(|f| self.ctx.rel(f)).collect();
        capture(git(&self.ctx.repo).arg("add").arg("--").args(&rel))?;
        let message = format!("manax: {}", self.msgs.join("; "));

        if self.ctx.no_apply {
            step(&format!(
                "saved ({}); apply with: mx rebuild",
                self.msgs.join("; ")
            ));
            return Ok(());
        }
        // Only the app profile changed? Then skip the system rebuild (no sudo).
        let scope = if self.host.system_key(&self.cat)
            == self.host.before().system_key(&self.cat.before())
        {
            Scope::Apps
        } else {
            Scope::All
        };
        if self.rebuild
            && let Err(e) = apply(self.ctx, Mode::Switch, scope)
        {
            self.restore();
            let _ = capture(
                git(&self.ctx.repo)
                    .arg("add")
                    .arg("-A")
                    .arg("--")
                    .args(&rel),
            );
            bail!("{e:#}\nnothing changed: the config files were put back");
        }
        commit(self.ctx, &rel, &message)?;
        println!("{} {}", green("✓"), self.msgs.join("; "));
        Ok(())
    }
}

fn commit(ctx: &Ctx, files: &[&Path], message: &str) -> Result<()> {
    let staged = capture(
        git(&ctx.repo)
            .args(["diff", "--cached", "--name-only", "--"])
            .args(files),
    )?;
    if staged.trim().is_empty() {
        return Ok(());
    }
    capture(
        git(&ctx.repo)
            .args(["commit", "-q", "-m", message, "--"])
            .args(files),
    )
    .context("git commit")?;
    note(&format!("committed in {}: {message}", ctx.repo.display()));
    Ok(())
}

/// What a change needs rebuilt.
#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    /// only the app profile: evaluates just the apps, no sudo, seconds
    Apps,
    /// app profile, then the whole system
    All,
}

/// Bring the app profile and (if needed) the system in line with the config.
/// If the system part fails before going live, the app profile is rolled back too.
pub fn apply(ctx: &Ctx, mode: Mode, scope: Scope) -> Result<()> {
    let profile = sys::apps_profile();
    let apps_before = std::fs::read_link(&profile)
        .ok()
        .map(|p| resolve_link(&profile, p));
    build_apps(ctx, mode)?;
    if scope == Scope::Apps || mode == Mode::Apps {
        return Ok(());
    }
    explain_moves();
    if let Err(e) = rebuild_system(ctx, mode) {
        if mode != Mode::Build
            && let Some(old) = apps_before
            && std::fs::read_link(&profile)
                .ok()
                .map(|p| resolve_link(&profile, p))
                != Some(old.clone())
        {
            let _ = capture(
                nix()
                    .arg("build")
                    .arg("--no-link")
                    .arg("--profile")
                    .arg(&profile)
                    .arg(&old),
            );
        }
        return Err(e);
    }
    Ok(())
}

/// Apps the running system has that now live in the app profile show up as REMOVED in
/// the system diff. Say so before that diff appears.
fn explain_moves() {
    let keys = |path: PathBuf| -> std::collections::BTreeSet<String> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["apps"].as_object().map(|o| o.keys().cloned().collect()))
            .unwrap_or_default()
    };
    let in_system = keys(PathBuf::from("/run/current-system/etc/manax/state.json"));
    let in_profile = keys(sys::apps_profile().join("share/manax/state.json"));
    let moving: Vec<&String> = in_system.intersection(&in_profile).collect();
    if !moving.is_empty() {
        note(&format!(
            "{} apps move from the system to your app profile; the system diff lists them as REMOVED, \
             but they stay installed (log out and back in once so PATH and menus pick up the profile)",
            moving.len()
        ));
    }
}

/// Profile links are relative (manax -> manax-12-link -> /nix/store/...): follow them.
fn resolve_link(link: &Path, target: PathBuf) -> PathBuf {
    let full = if target.is_absolute() {
        target
    } else {
        link.parent().unwrap_or(Path::new("/")).join(target)
    };
    std::fs::canonicalize(&full).unwrap_or(full)
}

fn build_apps(ctx: &Ctx, mode: Mode) -> Result<()> {
    let attr = format!("{}#manaxApps.{}", ctx.repo.display(), ctx.host);
    if mode == Mode::Build {
        let out = progress::nix_build(
            "building apps (no switch)",
            nix().args(["build", "--no-link", "--print-out-paths", &attr]),
        )?;
        note(&format!("built {}", out.trim()));
        return Ok(());
    }
    let profile = sys::apps_profile();
    if let Some(dir) = profile.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let before = std::fs::read_link(&profile)
        .ok()
        .map(|p| resolve_link(&profile, p));
    progress::nix_build(
        "updating apps (no sudo)",
        nix()
            .arg("build")
            .arg("--no-link")
            .arg("--profile")
            .arg(&profile)
            .arg(&attr),
    )?;
    let after = std::fs::read_link(&profile)
        .ok()
        .map(|p| resolve_link(&profile, p));
    match (before, after) {
        (Some(b), Some(a)) if a != b => {
            crate::diff::summarize("apps", &b, &a, "share/manax/state.json");
        }
        (Some(_), Some(_)) => note("apps unchanged"),
        _ => {}
    }
    session_check(&profile);
    Ok(())
}

/// The app profile reaches PATH and launchers at login. A session started before that
/// (or before the pkg -> manax rename) won't see changes until you log in again.
fn session_check(profile: &Path) {
    let path = std::env::var("PATH").unwrap_or_default();
    let bin = profile.join("bin").display().to_string();
    if path.split(':').any(|p| p == bin) {
        return;
    }
    let old = sys::apps_profile().with_file_name("pkg");
    let stale = path.split(':').any(|p| Path::new(p) == old.join("bin"));
    warn(&format!(
        "this session doesn't use the app profile yet{}: log out and back in to see these changes{}",
        if stale {
            " (it still uses the old pkg one)"
        } else {
            ""
        },
        if stale {
            ", then delete the old one: rm ~/.local/state/nix/profiles/pkg*"
        } else {
            ""
        }
    ));
}

pub(crate) fn rebuild_system(ctx: &Ctx, mode: Mode) -> Result<()> {
    let verb = match mode {
        Mode::Switch | Mode::Apps => "switch",
        Mode::Boot => "boot",
        Mode::Test => "test",
        Mode::Build => "build",
    };
    // Build first, as you (no sudo), with the progress box; sudo only to activate it.
    let attr = format!("{}.config.system.build.toplevel", ctx.flake_attr());
    let title = if mode == Mode::Build {
        format!("building {} (no switch)", ctx.host)
    } else {
        format!("building the system: {}", ctx.host)
    };
    let out = progress::nix_build(
        &title,
        nix().args(["build", "--no-link", "--print-out-paths", &attr]),
    )?;
    let new = PathBuf::from(out.trim());
    if mode == Mode::Build {
        note(&format!("built {}", new.display()));
        return Ok(());
    }
    let before = sys::current_system();
    if before.as_deref() == Some(new.as_path()) && mode != Mode::Boot {
        note("system unchanged");
        return Ok(());
    }
    step(&format!("activating ({verb}, needs sudo)"));
    sys::sudo_auth()?;
    if mode != Mode::Test {
        run(Command::new("sudo")
            .args([
                "nix-env",
                "--profile",
                "/nix/var/nix/profiles/system",
                "--set",
            ])
            .arg(&new))?;
    }
    // Like nixos-rebuild: run the switch as its own unit, so it finishes even if the
    // terminal or session that started it goes away.
    let result = progress::command_box(
        &format!("activating the new system ({verb})"),
        Command::new("sudo")
            .args([
                "systemd-run",
                "-E",
                "LOCALE_ARCHIVE",
                "-E",
                "NIXOS_INSTALL_BOOTLOADER",
                "--collect",
                "--no-ask-password",
                "--pipe",
                "--quiet",
                "--service-type=exec",
                "--unit=manax-switch-to-configuration",
            ])
            .arg(new.join("bin/switch-to-configuration"))
            .arg(verb),
        progress::Watch::default(),
    );
    if let Ok(out) = &result {
        // the box hid the output; keep what needs attention
        for l in out.lines().filter(|l| {
            let l = l.to_lowercase();
            l.contains("warning") || l.contains("failed") || l.contains("error")
        }) {
            warn(l.trim());
        }
    }
    if let Err(e) = result {
        // Activation can fail *after* switching (a service that won't start). The new
        // system is live then, so the config must stay as it is.
        if mode != Mode::Boot && sys::current_system() != before {
            warn(&format!(
                "the new system is active, but some part of activating it failed (see above): {e:#}"
            ));
            return Ok(());
        }
        return Err(e);
    }
    if let Some(b) = before {
        crate::diff::summarize("system", &b, &new, "etc/manax/state.json");
    }
    // flatpaks download after the switch (the module keeps the installer from blocking
    // it): follow the installer so it doesn't look stuck
    if mode != Mode::Boot {
        match progress::follow_unit(
            "installing flatpaks from Flathub",
            "flatpak-managed-install.service",
        ) {
            Ok(true) => println!("{} flatpaks installed", green("✓")),
            Ok(false) => {}
            Err(e) => warn(&format!("{e:#}; the system itself is active")),
        }
    }
    Ok(())
}

// ---------- read-only ----------

pub fn list(ctx: &Ctx, profile: Option<String>, installed: bool) -> Result<()> {
    let s = Session::open(ctx)?;
    let running = Running::load();
    if !running.known {
        ui::warn(
            "the running system wasn't built with manax yet; showing what the config says (run `mx rebuild`)",
        );
    }
    match profile.as_deref() {
        None => {
            let strays = scan::strays(&s.cat, &s.host, &running);
            ui::overview(&s.cat, &s.host, &running, &strays, installed);
            println!(
                " {}",
                dim(&format!(
                    "manax {} · mx info manax",
                    crate::itself::version(ctx)
                ))
            );
        }
        Some("none" | "no-profile") => {
            let apps = s.cat.unprofiled();
            if !apps.is_empty() {
                println!(
                    " {}  {}",
                    bold("no-profile"),
                    dim("in the catalog but not in a profile")
                );
                ui::profile_table(&s.cat, &s.host, &running, &apps, installed);
                println!();
            }
            println!(
                " {}  {}",
                bold("outside manax"),
                dim("installed some other way")
            );
            ui::strays_table(&scan::strays(&s.cat, &s.host, &running));
        }
        Some(p) => {
            if !s.cat.has_profile(p) {
                bail!(
                    "no profile '{p}'. Profiles: {}",
                    s.cat.profiles().join(", ")
                );
            }
            let state = if s.host.profile_on(p) {
                green("on")
            } else {
                dim("off")
            };
            println!(
                " {}  {state}  {}",
                bold(p),
                dim(&s.cat.description(p).unwrap_or_default())
            );
            ui::profile_table(&s.cat, &s.host, &running, &s.cat.profile_apps(p), installed);
        }
    }
    Ok(())
}

pub fn info(ctx: &Ctx, app: &str) -> Result<()> {
    let s = Session::open(ctx)?;
    if app == crate::itself::NAME && !s.cat.has_app(app) {
        crate::itself::info(ctx);
        return Ok(());
    }
    let running = Running::load();
    if !s.cat.has_app(app) {
        let strays = scan::strays(&s.cat, &s.host, &running);
        if let Some(st) = strays.iter().find(|x| x.name == app) {
            println!(
                "{} is installed outside manax ({}): {}",
                bold(app),
                st.kind,
                st.detail
            );
            print_declared_in(ctx, app);
            if st.kind == "system" {
                println!(
                    "adopt it: mx add {app} -p <profile>  (then drop it from the module that installs it)"
                );
            } else {
                println!(
                    "adopt it: mx add {app} -p <profile> --appimage <url>  (or --flake / --flatpak), then delete the loose copy"
                );
            }
            return Ok(());
        }
        bail!("'{app}' isn't in the catalog. Search nixpkgs: mx search {app}");
    }
    let spec = s.cat.spec(app);
    let st = Status::of(&s.cat, &s.host, &running, app);
    let run = running.apps.get(app);
    let mut rows: Vec<(&str, String)> = vec![
        (
            "status",
            format!(
                "{} {}",
                st.icon(),
                match st {
                    Status::Installed => "installed",
                    Status::NotInstalled => "not installed",
                    Status::WillInstall => "installs on next rebuild",
                    Status::WillRemove => "removed on next rebuild",
                }
            ),
        ),
        (
            "profile",
            match s.cat.profile_of(app) {
                Some(p) => format!("{p} ({})", if s.host.profile_on(&p) { "on" } else { "off" }),
                None => "none".into(),
            },
        ),
        ("source", spec.source.clone()),
        ("from", spec.origin(app)),
        (
            "settings",
            if spec.settings.is_empty() {
                String::new()
            } else {
                spec.settings
                    .iter()
                    .map(|(k, v)| format!("{k} = {}", v.to_string().trim()))
                    .collect::<Vec<_>>()
                    .join("\n")
            },
        ),
        (
            "goes into",
            if spec.is_system() {
                "the system (changes need sudo)".into()
            } else {
                "your app profile (no sudo)".into()
            },
        ),
    ];
    if let Some(r) = run {
        if let Some(v) = r.version.clone().filter(|v| !v.is_empty()) {
            rows.push(("version", v));
        }
        if let Some(p) = &r.path {
            rows.push(("path", p.clone()));
            if let Some(n) = sys::closure_sizes(std::slice::from_ref(p)).get(p) {
                rows.push(("size", sys::human_size(*n)));
            }
        }
    }
    if spec.source == "nixpkgs" {
        let attr = spec.attr.clone().unwrap_or_else(|| app.to_string());
        let base = format!("{}.pkgs.{attr}.meta", ctx.flake_attr());
        if let Ok(d) = capture(nix().args(["eval", "--raw", &format!("{base}.description")])) {
            rows.push(("about", d));
        }
        if let Ok(h) = capture(nix().args(["eval", "--raw", &format!("{base}.homepage")])) {
            rows.push(("homepage", h));
        }
    }
    if let Some(d) = declared_in(ctx, app) {
        rows.push(("also in", d));
    }
    rows.retain(|(k, v)| *k != "settings" || !v.is_empty());
    ui::kv_table(app, &rows);
    Ok(())
}

/// Mentions of an app in the repo's .nix files (outside manax's own files).
fn declared_in(ctx: &Ctx, app: &str) -> Option<String> {
    let out = capture(git(&ctx.repo).args(["grep", "-n", "-w", "-F", app, "--", "*.nix"])).ok()?;
    let hits: Vec<&str> = out
        .lines()
        .filter(|l| !l.starts_with("packages/"))
        .take(5)
        .collect();
    (!hits.is_empty()).then(|| hits.join("\n"))
}

fn print_declared_in(ctx: &Ctx, app: &str) {
    if let Some(d) = declared_in(ctx, app) {
        println!(
            "{} {}",
            dim("also declared in:"),
            d.replace('\n', "\n                  ")
        );
    }
}

pub fn search(ctx: &Ctx, query: &[String]) -> Result<()> {
    let s = Session::open(ctx)?;
    let running = Running::load();
    step("searching nixpkgs (your system's revision)");
    let out = capture(
        nix()
            .args(["search", "--json", "--inputs-from"])
            .arg(&ctx.repo)
            .arg("nixpkgs")
            .args(query),
    )
    .context("nix search")?;
    let json: serde_json::Value = serde_json::from_str(&out)?;
    let Some(obj) = json.as_object() else {
        bail!("unexpected nix search output")
    };
    let mut hits: Vec<(String, String, String)> = obj
        .iter()
        .map(|(k, v)| {
            let attr = k.splitn(3, '.').nth(2).unwrap_or(k).to_string();
            (
                attr,
                v["version"].as_str().unwrap_or("").to_string(),
                v["description"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let q = query.join(" ").to_lowercase();
    hits.sort_by_key(|(a, _, _)| {
        (
            a.to_lowercase() != q,
            !a.to_lowercase().starts_with(&q),
            a.len(),
            a.clone(),
        )
    });
    let total = hits.len();
    let mut t = ui::new_table(&["", "attr", "version", "description"]);
    for (attr, ver, desc) in hits.iter().take(30) {
        let mark = if s.cat.has_app(attr) {
            ui::status_cell(Status::of(&s.cat, &s.host, &running, attr))
        } else {
            Cell::new("")
        };
        t.add_row(vec![
            mark,
            Cell::new(attr),
            Cell::new(ui::truncate(ver, 18)),
            Cell::new(ui::truncate(desc, 70)),
        ]);
    }
    println!("{t}");
    if total > 30 {
        note(&format!("showing 30 of {total}; be more specific"));
    }
    note("install: mx add <attr> -p <profile>   ·   try first: mx try <attr>");
    Ok(())
}

pub fn try_apps(ctx: &Ctx, apps: &[String]) -> Result<()> {
    let s = Session::open(ctx)?;
    // --inputs-from: `nixpkgs`, `helium`, ... mean your nixos-config's locked inputs
    let refs: Vec<String> = apps
        .iter()
        .map(|a| {
            let spec = s.cat.spec(a);
            match spec.source.as_str() {
                "flake" => format!(
                    "{}#{}",
                    spec.input.as_deref().unwrap_or(a),
                    spec.package.as_deref().unwrap_or("default")
                ),
                _ => format!("nixpkgs#{}", spec.attr.unwrap_or_else(|| a.clone())),
            }
        })
        .collect();
    step(&format!(
        "temporary shell with {} (exit to leave; nothing is installed)",
        apps.join(", ")
    ));
    run(nix()
        .args(["shell", "--impure", "--inputs-from"])
        .arg(&ctx.repo)
        .args(&refs)
        .env("NIXPKGS_ALLOW_UNFREE", "1"))
}

pub fn names(ctx: &Ctx, apps: bool) -> Result<()> {
    let cat = Catalog::load(ctx.catalog_path())?;
    for n in if apps { cat.all_apps() } else { cat.profiles() } {
        println!("{n}");
    }
    Ok(())
}

// ---------- changes ----------

pub fn add(ctx: &Ctx, mut a: AddArgs) -> Result<()> {
    let mut s = Session::open(ctx)?;
    let app_name = a.app.clone();
    let app = app_name.as_str();
    let exists = s.cat.has_app(app);
    let has_source_flag = a.attr.is_some()
        || a.flake.is_some()
        || a.input.is_some()
        || a.flatpak.is_some()
        || a.appimage.is_some()
        || !a.nixos.is_empty()
        || a.custom;

    if exists
        && let (Some(p), Some(cur)) = (&a.profile, s.cat.profile_of(app))
        && *p != cur
    {
        bail!("{app} is already in profile '{cur}'. Move it with: mx mv {app} {p}");
    }

    // Where it comes from
    let mut spec = if exists {
        s.cat.spec(app)
    } else {
        Spec::nixpkgs()
    };
    if has_source_flag || !exists {
        spec = Spec::nixpkgs();
        if let Some(url) = &a.flake {
            let input = a.input.clone().unwrap_or_else(|| app.to_string());
            add_flake_input(&mut s, &input, url, crate::flake::follows_nixpkgs(url))?;
            spec.source = "flake".into();
            spec.input = Some(input);
            spec.package = a.package.clone();
        } else if let Some(input) = &a.input {
            spec.source = "flake".into();
            spec.input = Some(input.clone());
            spec.package = a.package.clone();
        } else if let Some(id) = &a.flatpak {
            spec.source = "flatpak".into();
            spec.id = Some(id.clone());
            let flake = std::fs::read_to_string(ctx.repo.join("flake.nix")).unwrap_or_default();
            if !flake.contains("nix-flatpak") {
                warn(
                    "flatpaks need nix-flatpak's NixOS module in flake.nix (github:gmodena/nix-flatpak)",
                );
            }
        } else if let Some(url) = &a.appimage {
            step(&format!("downloading {url} to get its hash"));
            let out = progress::nix_build(
                "downloading",
                nix().args(["store", "prefetch-file", "--json", url]),
            )?;
            let json: serde_json::Value = serde_json::from_str(&out)?;
            spec.source = "appimage".into();
            spec.url = Some(url.clone());
            spec.hash = json["hash"].as_str().map(String::from);
            spec.version = a.version.clone();
        } else if !a.nixos.is_empty() {
            spec.source = "nixos".into();
            spec.enable = a.nixos.clone();
            spec.matches = vec![app.to_string()];
        } else if a.custom {
            let path = ctx.custom_path(app);
            if !path.exists() {
                std::fs::create_dir_all(path.parent().unwrap())?;
                std::fs::write(
                    &path,
                    format!(
                        "# Built by manax for the `{app}` app. Return a package (derivation).\n{{ pkgs, lib, inputs, ... }}:\npkgs.{app}\n"
                    ),
                )?;
                bail!(
                    "created {}: edit it, then run this command again",
                    ctx.rel(&path).display()
                );
            }
            spec.source = "custom".into();
            s.touch(path);
        } else {
            spec.attr = a.attr.clone();
        }
    }
    if a.system {
        spec.system = true;
    }
    let spec_changed = has_source_flag || a.system;

    if spec.source == "nixpkgs" {
        let attr = spec.attr.clone().unwrap_or_else(|| app.to_string());
        let expr = format!("{}.pkgs.{attr}.name", ctx.flake_attr());
        if capture(nix().args(["eval", "--raw", &expr])).is_err() {
            bail!("'{attr}' isn't in nixpkgs. Find the right name with: mx search {app}");
        }
    }

    if !exists && a.profile.is_none() {
        a.profile = choose_profile(&s.cat, app)?;
    }
    if let Some(p) = a.profile.clone() {
        ensure_profile(&mut s, &p)?;
    }
    if !exists || a.profile.is_some() {
        s.cat.set_profile(app, a.profile.as_deref())?;
    }
    if spec.source != "nixpkgs" || spec.attr.is_some() || spec.system || spec_changed {
        s.cat.set_spec(app, &spec);
    }
    let was = s.host.wants(&s.cat, app);
    s.host.set_wanted(&s.cat, app, true);
    let where_ = a
        .profile
        .clone()
        .or_else(|| s.cat.profile_of(app))
        .unwrap_or_else(|| "no profile".into());
    s.msg(if exists && was {
        format!("update {app}")
    } else {
        format!("install {app} ({where_})")
    });

    print_declared_in(ctx, app);
    s.finish()
}

/// Add prepared catalog entries in one change. `prep` runs first inside the session
/// (write a flake input, copy files), so a failed rebuild undoes it too.
pub fn add_specs(
    ctx: &Ctx,
    items: Vec<(String, Spec)>,
    profile: Option<String>,
    prep: impl FnOnce(&mut Session) -> Result<()>,
) -> Result<()> {
    let mut s = Session::open(ctx)?;
    for (app, _) in &items {
        if s.cat.has_app(app) {
            bail!(
                "'{app}' is already in the catalog (mx info {app}); pick another name with --name"
            );
        }
    }
    let mut profile = profile;
    if profile.is_none() {
        let names: Vec<&str> = items.iter().map(|(a, _)| a.as_str()).collect();
        profile = choose_profile(&s.cat, &names.join(", "))?;
    }
    if let Some(p) = profile.clone() {
        ensure_profile(&mut s, &p)?;
    }
    prep(&mut s)?;
    for (app, spec) in &items {
        s.cat.set_profile(app, profile.as_deref())?;
        s.cat.set_spec(app, spec);
        s.host.set_wanted(&s.cat, app, true);
        s.msg(format!(
            "install {app} ({}, {})",
            spec.source,
            profile.as_deref().unwrap_or("no profile")
        ));
    }
    s.finish()
}

pub(crate) fn add_flake_input(s: &mut Session, name: &str, url: &str, follows: bool) -> Result<()> {
    let path = s.ctx.repo.join("flake.nix");
    let text = std::fs::read_to_string(&path)?;
    if text.contains(&format!("{name}.url")) || text.contains(&format!("{name} = {{")) {
        note(&format!("flake input '{name}' already exists; using it"));
        return Ok(());
    }
    let marker = text
        .lines()
        .position(|l| l.contains("manax:inputs"))
        .context("flake.nix has no `# manax:inputs` marker line inside `inputs = { ... }`; add one where manax should put new inputs")?;
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let indent: String = lines[marker]
        .chars()
        .take_while(|c| c.is_whitespace())
        .collect();
    let entry = if follows {
        // one nixpkgs for everything: smaller downloads, same libraries as the system
        format!("{indent}{name} = {{ url = \"{url}\"; inputs.nixpkgs.follows = \"nixpkgs\"; }};")
    } else {
        format!("{indent}{name}.url = \"{url}\";")
    };
    lines.insert(marker + 1, entry);
    s.touch(path.clone());
    s.touch(s.ctx.repo.join("flake.lock"));
    std::fs::write(&path, lines.join("\n") + "\n")?;
    // new files (a copied local flake) must be known to git before nix can see them
    let new: Vec<PathBuf> = s
        .others
        .iter()
        .filter(|(_, old)| old.is_none())
        .map(|(p, _)| p.clone())
        .collect();
    if !new.is_empty() {
        capture(git(&s.ctx.repo).args(["add", "-N", "--"]).args(&new))?;
    }
    step(&format!("locking new flake input {name}"));
    if let Err(e) = progress::nix_build(
        "locking flake inputs",
        nix().args(["flake", "lock"]).arg(&s.ctx.repo),
    )
    .map(drop)
    {
        s.restore();
        return Err(e);
    }
    Ok(())
}

pub fn install(ctx: &Ctx, apps: &[String]) -> Result<()> {
    let mut s = Session::open(ctx)?;
    for app in apps {
        if !s.cat.has_app(app) {
            bail!("'{app}' isn't in the catalog. Add it: mx add {app} -p <profile>");
        }
        if s.host.wants(&s.cat, app) {
            note(&format!("{app} is already installed"));
            continue;
        }
        s.host.set_wanted(&s.cat, app, true);
        s.msg(format!("install {app}"));
    }
    s.finish()
}

/// `mx uninstall`: off this machine, still in the catalog to install again later.
pub fn uninstall(ctx: &Ctx, apps: &[String]) -> Result<()> {
    if is_self(apps)? {
        return crate::itself::remove(ctx);
    }
    let mut s = Session::open(ctx)?;
    let mut outside = vec![];
    for app in apps {
        if !s.cat.has_app(app) {
            outside.push(app.clone());
            continue;
        }
        if !s.host.wants(&s.cat, app) {
            note(&format!("{app} isn't installed"));
            continue;
        }
        s.host.set_wanted(&s.cat, app, false);
        s.msg(format!("uninstall {app}"));
    }
    // things manax didn't install can only go away completely
    for app in &outside {
        remove_outside(ctx, &s.cat, &s.host, app)?;
    }
    if s.msgs.is_empty() {
        return Ok(());
    }
    s.finish()
}

/// `mx remove`: uninstall and drop from the catalog. Works on anything `mx list` shows:
/// catalog apps, AppImages, flatpaks and `nix profile` installs made by hand, loose binaries.
pub fn remove(ctx: &Ctx, apps: &[String]) -> Result<()> {
    if is_self(apps)? {
        return crate::itself::remove(ctx);
    }
    let mut s = Session::open(ctx)?;
    let mut outside = vec![];
    for app in apps {
        if !s.cat.has_app(app) {
            outside.push(app.clone());
            continue;
        }
        let spec = s.cat.spec(app);
        s.host.forget(app);
        s.cat.forget(app);
        s.msg(format!("remove {app}"));
        if let Some(input) = spec.flake_input(app) {
            let used = s
                .cat
                .all_apps()
                .iter()
                .any(|a| s.cat.spec(a).flake_input(a).as_deref() == Some(input.as_str()));
            if used {
                note(&format!(
                    "the flake input '{input}' stays: other apps use it"
                ));
            } else if ui::confirm(
                &format!(
                    "nothing else uses the flake input '{input}'. Remove it from flake.nix too?"
                ),
                false,
            ) {
                remove_flake_input(&mut s, &input)?;
            } else {
                note(&format!(
                    "the flake input '{input}' stays in flake.nix (mx flake ls)"
                ));
            }
        }
    }
    for app in &outside {
        remove_outside(ctx, &s.cat, &s.host, app)?;
    }
    if s.msgs.is_empty() {
        return Ok(());
    }
    s.finish()
}

/// `mx remove manax`: only on its own (unless the catalog has an app of that name).
fn is_self(apps: &[String]) -> Result<bool> {
    if !apps.iter().any(|a| a == crate::itself::NAME) {
        return Ok(false);
    }
    if apps.len() > 1 {
        bail!("remove manax on its own: mx remove manax");
    }
    Ok(true)
}

/// Delete a one-line flake input (`name.url = ...;` or `name = { ... };`) and relock.
fn remove_flake_input(s: &mut Session, name: &str) -> Result<()> {
    let path = s.ctx.repo.join("flake.nix");
    let text = std::fs::read_to_string(&path)?;
    let mut lines: Vec<&str> = text.lines().collect();
    let Some(i) = lines.iter().position(|l| {
        let t = l.trim_start();
        t.starts_with(&format!("{name}.url")) || t.starts_with(&format!("{name} = {{"))
    }) else {
        note(&format!(
            "couldn't find the input '{name}' in flake.nix; leaving it"
        ));
        return Ok(());
    };
    let l = lines[i].trim_end();
    if !l.ends_with(';') || l.matches('{').count() != l.matches('}').count() {
        note(&format!(
            "the input '{name}' spans several lines in flake.nix; remove it by hand"
        ));
        return Ok(());
    }
    lines.remove(i);
    s.touch(path.clone());
    s.touch(s.ctx.repo.join("flake.lock"));
    std::fs::write(&path, lines.join("\n") + "\n")?;
    step(&format!("dropping flake input {name}"));
    if let Err(e) = progress::nix_build(
        "locking flake inputs",
        nix().args(["flake", "lock"]).arg(&s.ctx.repo),
    )
    .map(drop)
    {
        s.restore();
        return Err(e);
    }
    s.msg(format!("drop input {name}"));
    Ok(())
}

/// The profile for a new app: asked when not given (no terminal: none).
fn choose_profile(cat: &Catalog, app: &str) -> Result<Option<String>> {
    let profiles = cat.profiles();
    if profiles.is_empty() || !ui::interactive() {
        return Ok(None);
    }
    let mut rows: Vec<Vec<String>> = profiles
        .iter()
        .map(|p| vec![p.clone(), cat.description(p).unwrap_or_default()])
        .collect();
    rows.push(vec![
        "(none)".into(),
        "no profile; group it later with mx mv".into(),
    ]);
    let i = ui::pick(
        &format!("which profile for {app}?"),
        &["profile", ""],
        &rows,
        false,
    )?[0];
    Ok(profiles.get(i).cloned())
}

/// A profile named with -p that doesn't exist yet: ask before creating it (no terminal: create).
fn ensure_profile(s: &mut Session, p: &str) -> Result<()> {
    if s.cat.has_profile(p) {
        return Ok(());
    }
    if ui::interactive()
        && !ui::confirm(
            &format!(
                "there's no profile '{p}' (have: {}). Create it?",
                s.cat.profiles().join(", ")
            ),
            true,
        )
    {
        bail!("cancelled");
    }
    s.cat.add_profile(p, None)?;
    s.host.add("profiles", p);
    note(&format!("new profile '{p}' (on)"));
    Ok(())
}

/// Remove something installed outside the config, wherever it lives.
fn remove_outside(ctx: &Ctx, cat: &Catalog, host: &HostCfg, app: &str) -> Result<()> {
    if let Some(l) = crate::appimage::find(app) {
        crate::appimage::remove(&l)?;
        println!("{} removed {} (AppImage)", green("✓"), l.file.display());
        return Ok(());
    }
    let want = app.to_lowercase();
    if let Some((id, ..)) = crate::flatpak::installed()
        .into_iter()
        .find(|f| f.0 == app || crate::flatpak::short(&f.0) == want)
    {
        step(&format!("uninstalling flatpak {id}"));
        crate::flatpak::uninstall(&id)?;
        println!("{} removed {id} (flatpak)", green("✓"));
        return Ok(());
    }
    let strays = scan::strays(cat, host, &Running::load());
    let Some(st) = strays.iter().find(|x| x.name == app) else {
        bail!("nothing called '{app}' is installed (mx list shows everything)");
    };
    match st.kind.as_str() {
        "nix profile" => {
            progress::nix_build(
                "removing from nix profile",
                nix().args(["profile", "remove", app]),
            )?;
            println!("{} removed {app} (nix profile)", green("✓"));
        }
        "~/.local/bin" | "~/Applications" => {
            if !ui::confirm(&format!("delete {}?", st.detail), false) {
                bail!("cancelled");
            }
            std::fs::remove_file(&st.detail)?;
            println!("{} deleted {}", green("✓"), st.detail);
        }
        _ => {
            print_declared_in(ctx, app);
            bail!(
                "{app} comes with the system config ({}), not from manax: remove it from the module that installs it, \
                 or hide it with: mx ignore {app}",
                st.detail
            );
        }
    }
    Ok(())
}

pub fn mv(ctx: &Ctx, app: &str, profile: &str) -> Result<()> {
    let mut s = Session::open(ctx)?;
    if !s.cat.has_app(app) {
        bail!("'{app}' isn't in the catalog");
    }
    let target = if profile == "none" {
        None
    } else {
        Some(profile)
    };
    let before = s.host.wants(&s.cat, app);
    s.cat.set_profile(app, target)?;
    s.host.forget(app);
    s.host.set_wanted(&s.cat, app, before);
    s.msg(format!("move {app} to {profile}"));
    s.rebuild = false; // what's installed doesn't change
    s.finish()
}

pub fn enable(ctx: &Ctx, profiles: &[String], on: bool, keep: &[String]) -> Result<()> {
    let mut s = Session::open(ctx)?;
    for p in profiles {
        if !s.cat.has_profile(p) {
            bail!(
                "no profile '{p}'. Profiles: {}",
                s.cat.profiles().join(", ")
            );
        }
        if on {
            if s.host.add("profiles", p) {
                s.msg(format!("enable {p}"));
            }
        } else if s.host.remove("profiles", p) {
            s.msg(format!("disable {p}"));
        }
    }
    for app in keep {
        let p = s.cat.profile_of(app);
        if !p.as_ref().is_some_and(|p| profiles.contains(p)) {
            bail!("--keep {app}: it isn't in {}", profiles.join(", "));
        }
        s.host.remove("removed", app);
        s.host.add("extra", app);
        s.msg(format!("keep {app}"));
    }
    s.finish()
}

pub fn profile_add(ctx: &Ctx, name: &str, description: Option<&str>) -> Result<()> {
    let mut s = Session::open(ctx)?;
    s.cat.add_profile(name, description)?;
    s.host.add("profiles", name);
    s.msg(format!("new profile {name}"));
    s.rebuild = false;
    s.finish()
}

pub fn profile_rm(ctx: &Ctx, name: &str) -> Result<()> {
    let mut s = Session::open(ctx)?;
    let apps = s.cat.profile_apps(name);
    let wanted: Vec<bool> = apps.iter().map(|a| s.host.wants(&s.cat, a)).collect();
    s.cat.remove_profile(name)?;
    s.host.remove("profiles", name);
    for (a, w) in apps.iter().zip(wanted) {
        s.host.forget(a);
        s.host.set_wanted(&s.cat, a, w);
    }
    s.msg(format!("delete profile {name}"));
    s.rebuild = false;
    if !apps.is_empty() {
        note(&format!(
            "its apps stay in the catalog without a profile: {}",
            apps.join(", ")
        ));
    }
    s.finish()
}

pub fn ignore(ctx: &Ctx, names: &[String], undo: bool) -> Result<()> {
    let mut s = Session::open(ctx)?;
    for n in names {
        let changed = if undo {
            s.host.remove("ignore", n)
        } else {
            s.host.add("ignore", n)
        };
        if changed {
            s.msg(format!("{} {n}", if undo { "unignore" } else { "ignore" }));
        }
    }
    s.rebuild = false;
    s.finish()
}

/// `mx rebuild`: apply the config as it is, then commit manax's files if they changed.
pub fn rebuild_cmd(ctx: &Ctx, mode: Mode) -> Result<()> {
    apply(
        ctx,
        mode,
        if mode == Mode::Apps {
            Scope::Apps
        } else {
            Scope::All
        },
    )?;
    if mode == Mode::Build {
        return Ok(());
    }
    let files = [
        ctx.catalog_path(),
        ctx.host_path(),
        ctx.repo.join("packages/custom"),
    ];
    let rel: Vec<&Path> = files
        .iter()
        .filter(|f| f.exists())
        .map(|f| ctx.rel(f))
        .collect();
    capture(git(&ctx.repo).arg("add").arg("--").args(&rel))?;
    commit(ctx, &rel, "manax: apply package changes")?;
    println!("{} system matches the config", green("✓"));
    Ok(())
}

pub fn update(ctx: &Ctx, inputs: &[String]) -> Result<()> {
    // AppImages with a GitHub source follow its releases; the rest are flake inputs
    let cat = Catalog::load(ctx.catalog_path())?;
    let followed: Vec<String> = cat
        .all_apps()
        .into_iter()
        .filter(|a| {
            let s = cat.spec(a);
            s.source == "appimage" && s.repo.is_some()
        })
        .filter(|a| inputs.is_empty() || inputs.contains(a))
        .collect();
    if !followed.is_empty() {
        update_appimages(ctx, &followed)?;
    }
    let named = !inputs.is_empty();
    let inputs: Vec<String> = inputs
        .iter()
        .filter(|i| !followed.contains(i))
        .cloned()
        .collect();
    if named && inputs.is_empty() {
        return Ok(()); // only AppImages were named
    }
    let inputs = inputs.as_slice();
    let lock = ctx.repo.join("flake.lock");
    let old = std::fs::read(&lock).ok();
    step(&format!(
        "updating {}",
        if inputs.is_empty() {
            "all flake inputs".to_string()
        } else {
            inputs.join(", ")
        }
    ));
    progress::nix_build(
        "updating flake inputs",
        nix()
            .args(["flake", "update"])
            .args(inputs)
            .arg("--flake")
            .arg(&ctx.repo),
    )?;
    if std::fs::read(&lock).ok() == old {
        note("already up to date");
        return Ok(());
    }
    if ctx.no_apply {
        step("flake.lock updated; apply with: mx rebuild");
        return Ok(());
    }
    if let Err(e) = apply(ctx, Mode::Switch, Scope::All) {
        if let Some(bytes) = old {
            std::fs::write(&lock, bytes)?;
        }
        bail!("{e:#}\nnothing changed: flake.lock was put back");
    }
    let msg = format!(
        "manax: update {}",
        if inputs.is_empty() {
            "all inputs".to_string()
        } else {
            inputs.join(", ")
        }
    );
    commit(ctx, &[Path::new("flake.lock")], &msg).or_else(|_| {
        capture(git(&ctx.repo).args(["add", "flake.lock"]))?;
        commit(ctx, &[Path::new("flake.lock")], &msg)
    })?;
    println!("{} updated", green("✓"));
    Ok(())
}

pub fn undo(ctx: &Ctx) -> Result<()> {
    let out = capture(git(&ctx.repo).args([
        "log",
        "-1",
        "-E",
        "--format=%H%x09%s",
        "--grep=^(pkg|manax): ",
    ]))?;
    let Some((sha, subject)) = out.trim().split_once('\t') else {
        bail!("no manax change to undo")
    };
    let files = capture(git(&ctx.repo).args(["show", "--name-only", "--format=", sha]))?;
    let files: Vec<&str> = files.lines().filter(|l| !l.is_empty()).collect();
    let dirty = capture(
        git(&ctx.repo)
            .args(["status", "--porcelain", "--"])
            .args(&files),
    )?;
    if !dirty.trim().is_empty() {
        bail!("these files have uncommitted changes, commit or discard them first:\n{dirty}");
    }
    step(&format!("undoing: {subject}"));
    let key = || -> Result<_> {
        let cat = Catalog::load(ctx.catalog_path())?;
        Ok(HostCfg::load(ctx.host_path())?.system_key(&cat))
    };
    let before = key()?;
    run(git(&ctx.repo).args(["revert", "--no-commit", sha]))?;
    let scope = if key()? == before {
        Scope::Apps
    } else {
        Scope::All
    };
    if ctx.no_apply {
        capture(git(&ctx.repo).args([
            "commit",
            "-q",
            "-m",
            &format!("manax: undo \"{subject}\""),
        ]))?;
        step("reverted in the config; apply with: mx rebuild");
        return Ok(());
    }
    if let Err(e) = apply(ctx, Mode::Switch, scope) {
        let _ = capture(git(&ctx.repo).args(["revert", "--abort"]));
        bail!("{e:#}\nnothing changed: the revert was aborted");
    }
    capture(git(&ctx.repo).args(["commit", "-q", "-m", &format!("manax: undo \"{subject}\"")]))?;
    println!("{} undone: {subject}", green("✓"));
    Ok(())
}

// ---------- flatpak / appimage ----------

pub fn flatpak_add(ctx: &Ctx, name: &str, profile: Option<String>) -> Result<()> {
    let id = crate::flatpak::resolve(name)?;
    // the app's own short name, also when it was picked from a fuzzy search
    let app = crate::flatpak::short(&id);
    let mut spec = Spec::nixpkgs();
    spec.source = "flatpak".into();
    spec.id = Some(id.clone());
    step(&format!("{app} = {id}"));
    add_specs(ctx, vec![(app, spec)], profile, |_| Ok(()))
}

pub fn flatpak_list(ctx: &Ctx) -> Result<()> {
    let s = Session::open(ctx)?;
    let running = Running::load();
    let installed = crate::flatpak::installed();
    let mut t = ui::new_table(&["", "app", "id", "version", "from"]);
    let mut declared = vec![];
    for app in s.cat.all_apps() {
        let spec = s.cat.spec(&app);
        if spec.source != "flatpak" {
            continue;
        }
        let id = spec.id.clone().unwrap_or_default();
        let version = installed
            .iter()
            .find(|f| f.0 == id)
            .map(|f| f.2.clone())
            .unwrap_or_default();
        declared.push(id.clone());
        t.add_row(vec![
            ui::status_cell(Status::of(&s.cat, &s.host, &running, &app)),
            Cell::new(&app),
            Cell::new(&id),
            Cell::new(version),
            Cell::new(format!(
                "catalog ({})",
                s.cat
                    .profile_of(&app)
                    .unwrap_or_else(|| "no profile".into())
            )),
        ]);
    }
    for (id, _, version, inst) in &installed {
        if declared.contains(id) {
            continue;
        }
        t.add_row(vec![
            Cell::new("⚠").fg(comfy_table::Color::Yellow),
            Cell::new(crate::flatpak::short(id)),
            Cell::new(id),
            Cell::new(version),
            Cell::new(format!("by hand ({inst})")),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("mx fk add <name> -p <profile>  ·  mx fk remove <name>  ·  mx fk search <words>")
    );
    Ok(())
}

/// New releases for AppImages that follow a GitHub repo: one change for all of them.
fn update_appimages(ctx: &Ctx, apps: &[String]) -> Result<()> {
    let mut s = Session::open(ctx)?;
    for app in apps {
        let old = s.cat.spec(app);
        step(&format!(
            "checking github:{} for a newer {app}",
            old.repo.as_deref().unwrap_or("")
        ));
        match crate::apsrc::refresh(&old) {
            Ok(Some(new)) => {
                s.msg(format!(
                    "update {app} {} → {}",
                    old.version.as_deref().unwrap_or("?"),
                    new.version.as_deref().unwrap_or("?")
                ));
                s.cat.set_spec(app, &new);
            }
            Ok(None) => note(&format!("{app} is up to date")),
            Err(e) => warn(&format!("{app}: {e:#}")),
        }
    }
    if s.msgs.is_empty() {
        return Ok(());
    }
    s.finish()
}

pub fn appimage_keep(
    ctx: &Ctx,
    name: &str,
    source: Option<&str>,
    profile: Option<String>,
) -> Result<()> {
    let loose = crate::appimage::find(name);
    let app = loose
        .as_ref()
        .map(|l| l.name.clone())
        .unwrap_or_else(|| name.to_string());
    if loose.is_none() && source.is_none() {
        bail!(
            "no AppImage '{name}' in ~/AppImages (mx ap ls). For a new one: mx ap keep {name} <owner/repo or URL>"
        );
    }
    let spec = crate::apsrc::spec_for(&app, loose.as_ref(), source)?;
    add_specs(ctx, vec![(app, spec)], profile, |_| Ok(()))?;
    if ctx.no_apply {
        if loose.is_some() {
            note("the loose copy stays until you apply (then: mx ap rm <app>)");
        }
    } else if let Some(l) = loose {
        crate::appimage::remove(&l)?;
        note(&format!("removed the loose copy {}", l.file.display()));
    }
    Ok(())
}
