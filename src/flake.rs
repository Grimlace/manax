//! `mx flake add <thing>`: one way in for anything that isn't in nixpkgs.
//!   github:o/r, https://github.com/o/r, any flake URL -> a flake input + its package(s)
//!   a repo without flake.nix -> nixpkgs / its AppImage release / a starter custom file
//!   ./thing.nix -> copied to packages/custom/<name>.nix
//!   ./dir with flake.nix -> copied to flakes/<name>/ in nixos-config, used as a path input
use crate::ctx::Ctx;
use crate::files::{Catalog, Spec};
use crate::ops;
use crate::sys::{capture, nix, pname_of_store_name};
use crate::ui::{self, bold, dim, note, step};
use anyhow::{Context, Result, bail};
use comfy_table::{Attribute, Cell};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Pkg {
    /// attribute under packages.<system>
    pub attr: String,
    /// app name from the derivation: "helium-0.22.6.1" -> "helium"
    pub name: String,
    pub description: String,
}

fn system() -> String {
    format!("{}-linux", std::env::consts::ARCH)
}

/// https://github.com/o/r(.git)(/tree/...) -> github:o/r, "o/r" -> github:o/r
pub fn normalize(s: &str) -> String {
    let s = s.trim().trim_end_matches('/');
    for (host, scheme) in [
        ("github.com", "github"),
        ("gitlab.com", "gitlab"),
        ("git.sr.ht", "sourcehut"),
    ] {
        for prefix in [
            format!("https://{host}/"),
            format!("http://{host}/"),
            format!("{host}/"),
        ] {
            if let Some(rest) = s.strip_prefix(&prefix) {
                let mut parts = rest.split('/');
                let (o, r) = (
                    parts.next().unwrap_or(""),
                    parts.next().unwrap_or("").trim_end_matches(".git"),
                );
                return format!("{scheme}:{o}/{r}");
            }
        }
    }
    if s.starts_with("https://") && !s.contains("?") {
        return format!("git+{s}");
    }
    if !s.contains(':') && s.split('/').count() == 2 {
        return format!("github:{s}");
    }
    s.to_string()
}

/// github:o/repo -> ("o", "repo")
fn github_parts(r: &str) -> Option<(String, String)> {
    let rest = r.strip_prefix("github:")?;
    let mut p = rest.split(['/', '?']);
    Some((p.next()?.to_string(), p.next()?.to_string()))
}

pub(crate) fn repo_name(r: &str) -> String {
    let tail = r.rsplit([':', '/']).find(|s| !s.is_empty()).unwrap_or(r);
    let tail = tail
        .split('?')
        .next()
        .unwrap_or(tail)
        .trim_end_matches(".git");
    tail.trim_start_matches("nix-flake-")
        .trim_start_matches("nix-")
        .trim_end_matches("-flake")
        .to_string()
}

/// The packages a flake has for this machine. Err(None-ish) when there's no flake.nix.
enum Probe {
    Flake {
        pkgs: Vec<Pkg>,
        modules: Vec<String>,
    },
    NoFlake,
}

fn probe(r: &str) -> Result<Probe> {
    let out = Command::new("nix")
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "flake",
            "show",
            "--json",
            r,
        ])
        .output()
        .context("running nix flake show")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("flake.nix")
            && (err.contains("does not exist") || err.contains("does not contain"))
        {
            return Ok(Probe::NoFlake);
        }
        bail!(
            "couldn't read {r}: {}",
            err.lines()
                .map(|l| l.trim().trim_start_matches("error:").trim())
                .filter(|l| !l.is_empty() && !l.starts_with("warning"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let mut pkgs: Vec<Pkg> = vec![];
    if let Some(obj) = v["packages"][system()].as_object() {
        for (attr, p) in obj {
            let drv = p["name"].as_str().unwrap_or(attr);
            let pkg = Pkg {
                attr: attr.clone(),
                name: pname_of_store_name(drv),
                description: p["description"].as_str().unwrap_or("").to_string(),
            };
            // `default` is usually another package under a second name: keep one
            match pkgs.iter_mut().find(|x| x.name == pkg.name) {
                Some(x) if attr == "default" => x.attr = "default".into(),
                Some(_) => {}
                None => pkgs.push(pkg),
            }
        }
    }
    pkgs.sort_by_key(|p| (p.attr != "default", p.name.clone()));
    let mut modules: Vec<String> = v["nixosModules"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    modules.sort_by_key(|m| (m != "default", m.clone()));
    Ok(Probe::Flake { pkgs, modules })
}

pub fn follows_nixpkgs(r: &str) -> bool {
    capture(nix().args(["flake", "metadata", "--json", r]))
        .ok()
        .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
        .is_some_and(|v| {
            v["locks"]["nodes"]["root"]["inputs"]
                .get("nixpkgs")
                .is_some()
        })
}

pub fn show(thing: &str) -> Result<()> {
    let r = normalize(thing);
    step(&format!("reading {r}"));
    match probe(&r)? {
        Probe::NoFlake => {
            println!(" {r} has no flake.nix; `mx flake add {thing}` looks for other ways in")
        }
        Probe::Flake { pkgs, modules } if pkgs.is_empty() && modules.is_empty() => {
            println!(" {r} has no packages for {} and no NixOS modules", system())
        }
        Probe::Flake { pkgs, modules } => {
            if !modules.is_empty() {
                println!(
                    " NixOS modules: {}  {}",
                    bold(&modules.join(", ")),
                    dim(&format!("(mx flake add {thing} --module)"))
                );
            }
            if pkgs.is_empty() {
                return Ok(());
            }
            let mut t = ui::new_table(&["app", "package", "about"]);
            for p in &pkgs {
                t.add_row(vec![
                    Cell::new(&p.name).add_attribute(Attribute::Bold),
                    Cell::new(&p.attr),
                    Cell::new(ui::truncate(&p.description, 70)),
                ]);
            }
            println!("{t}");
        }
    }
    Ok(())
}

/// What the input's packages become in the catalog.
fn pick_packages(r: &str, pkgs: Vec<Pkg>, wanted: &[String]) -> Result<Vec<Pkg>> {
    if !wanted.is_empty() {
        let mut out = vec![];
        let mut pkgs: Vec<Option<Pkg>> = pkgs.into_iter().map(Some).collect();
        for w in wanted {
            let i = pkgs
                .iter()
                .position(|p| p.as_ref().is_some_and(|p| p.attr == *w || p.name == *w))
                .with_context(|| format!("{r} has no package '{w}' (mx flake show {r})"))?;
            out.extend(pkgs[i].take());
        }
        return Ok(out);
    }
    if pkgs.is_empty() {
        bail!("{r} has no packages for {}", system());
    }
    let rows: Vec<Vec<String>> = pkgs
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.attr.clone(),
                ui::truncate(&p.description, 50),
            ]
        })
        .collect();
    let chosen = ui::pick(
        &format!("{r} has several packages; which?"),
        &["app", "package", "about"],
        &rows,
        true,
    )?;
    let mut pkgs: Vec<Option<Pkg>> = pkgs.into_iter().map(Some).collect();
    Ok(chosen.into_iter().filter_map(|i| pkgs[i].take()).collect())
}

pub fn add(
    ctx: &Ctx,
    thing: &str,
    profile: Option<String>,
    name: Option<String>,
    packages: &[String],
    module: Option<String>,
    yes: bool,
) -> Result<()> {
    // a path as given, or relative to nixos-config (packages/custom/x.nix)
    let mut path = PathBuf::from(shellexpand(thing));
    if !path.exists() && ctx.repo.join(thing).exists() {
        path = ctx.repo.join(thing);
    }
    if path.exists() {
        return add_local(ctx, &path, profile, name, packages);
    }
    let r = normalize(thing);
    step(&format!("reading {r}"));
    match probe(&r)? {
        Probe::Flake { pkgs, modules } => {
            // a NixOS module instead of packages: asked for, the only thing it has, or chosen
            let as_module = module.is_some()
                || (pkgs.is_empty() && !modules.is_empty())
                || (!modules.is_empty()
                    && packages.is_empty()
                    && !yes
                    && ui::interactive()
                    && ui::pick(
                        &format!(
                            "{r} has packages and NixOS modules ({}); add which?",
                            modules.join(", ")
                        ),
                        &["what"],
                        &[
                            vec!["a package (an app)".to_string()],
                            vec!["a NixOS module (programs.* / services.* options)".to_string()],
                        ],
                        false,
                    )?[0]
                        == 1);
            if as_module {
                return crate::nixmod::add(
                    ctx,
                    &r,
                    &modules,
                    module.as_deref(),
                    name,
                    profile,
                    follows_nixpkgs(&r),
                    yes,
                );
            }
            if !modules.is_empty() {
                note(&format!(
                    "it also has NixOS modules ({}): mx flake add {thing} --module",
                    modules.join(", ")
                ));
            }
            let pkgs = pick_packages(&r, pkgs, packages)?;
            let input = name.clone().unwrap_or_else(|| {
                if pkgs.len() == 1 {
                    pkgs[0].name.clone()
                } else {
                    repo_name(&r)
                }
            });
            let follows = follows_nixpkgs(&r);
            let items = pkgs
                .iter()
                .map(|p| {
                    let app = if pkgs.len() == 1 {
                        name.clone().unwrap_or(p.name.clone())
                    } else {
                        p.name.clone()
                    };
                    let mut s = Spec::nixpkgs();
                    s.source = "flake".into();
                    s.input = Some(input.clone()).filter(|i| *i != app);
                    s.package = Some(p.attr.clone()).filter(|a| a != "default");
                    (app, s)
                })
                .collect();
            ops::add_specs(ctx, items, profile, |s| {
                ops::add_flake_input(s, &input, &r, follows)
            })
        }
        Probe::NoFlake => no_flake(ctx, &r, profile, name, yes),
    }
}

fn shellexpand(s: &str) -> String {
    match s.strip_prefix("~/") {
        Some(rest) => crate::ctx::home().join(rest).display().to_string(),
        None => s.to_string(),
    }
}

/// A repo without flake.nix: nixpkgs, an AppImage release, or a starter file to fill in.
fn no_flake(
    ctx: &Ctx,
    r: &str,
    profile: Option<String>,
    name: Option<String>,
    yes: bool,
) -> Result<()> {
    let app = name.unwrap_or_else(|| repo_name(r).to_lowercase());
    note(&format!("{r} has no flake.nix"));

    // 1. nixpkgs has it?
    let expr = format!("{}.pkgs.{app}.name", ctx.flake_attr());
    if let Ok(drv) = capture(nix().args(["eval", "--raw", &expr]))
        && (yes || ui::confirm(&format!("nixpkgs has {drv}; install that?"), true))
    {
        return ops::add_specs(ctx, vec![(app, Spec::nixpkgs())], profile, |_| Ok(()));
    }

    // 2. an AppImage in its latest GitHub release?
    if let Some((owner, repo)) = github_parts(r)
        && let Ok(out) = capture(Command::new("curl").args(["-sSf", "--max-time", "20"]).arg(
            format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"),
        ))
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&out)
    {
        let tag = v["tag_name"]
            .as_str()
            .unwrap_or("")
            .trim_start_matches('v')
            .to_string();
        let assets: Vec<&str> = v["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["browser_download_url"].as_str())
            .filter(|u| u.to_lowercase().ends_with(".appimage"))
            .collect();
        // this machine's build first; several left -> ask which
        let arch: Vec<&str> = assets
            .iter()
            .copied()
            .filter(|u| {
                let l = u.to_lowercase();
                l.contains("x86_64") || l.contains("amd64") || l.contains("x64")
            })
            .collect();
        let candidates = if arch.is_empty() {
            assets.clone()
        } else {
            arch
        };
        let best = if candidates.len() > 1 && !yes && ui::interactive() {
            let rows: Vec<Vec<String>> = candidates
                .iter()
                .map(|u| vec![u.rsplit('/').next().unwrap_or(u).to_string()])
                .collect();
            let i = ui::pick("which AppImage?", &["file"], &rows, false)?[0];
            Some(candidates[i])
        } else {
            candidates.first().copied()
        };
        if let Some(url) = best
            && (yes
                || ui::confirm(
                    &format!(
                        "its latest release ({tag}) has an AppImage ({}); use that?",
                        url.rsplit('/').next().unwrap_or(url)
                    ),
                    true,
                ))
        {
            let spec = appimage_spec(url, &tag)?;
            return ops::add_specs(ctx, vec![(app, spec)], profile, |_| Ok(()));
        }
    }

    // 3. a starter custom package to fill in
    let file = ctx.custom_path(&app);
    if file.exists() {
        bail!(
            "{} already exists; add it with: mx flake add {}",
            ctx.rel(&file).display(),
            ctx.rel(&file).display()
        );
    }
    let src = match github_parts(r) {
        Some((o, repo)) => format!(
            "  src = fetchFromGitHub {{\n    owner = \"{o}\";\n    repo = \"{repo}\";\n    rev = \"main\";           # a tag or commit\n    hash = lib.fakeHash;     # build once; nix prints the right hash\n  }};"
        ),
        None => format!(
            "  src = fetchgit {{\n    url = \"{r}\";\n    rev = \"main\";\n    hash = lib.fakeHash;\n  }};"
        ),
    };
    let rel = ctx.rel(&file).display().to_string();
    // without a terminal (and without --yes) nothing is written: just say how
    if !(yes
        || ui::confirm(
            &format!(
                "no nixpkgs entry or AppImage either. Write a starter package to fill in ({rel})?"
            ),
            false,
        ))
    {
        bail!("nothing added. To package it yourself: mx flake add {r} --yes  (writes {rel})");
    }
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(
        &file,
        format!(
            "# {app}: built from source by manax. Fill in how to build it, then: mx flake add {rel}\n\
             {{ lib, stdenv, fetchFromGitHub, fetchgit, ... }}:\n\
             stdenv.mkDerivation {{\n  pname = \"{app}\";\n  version = \"0-unstable\";\n{src}\n\
             \n  # nativeBuildInputs = [ ];  buildInputs = [ ];\n  # For Rust: rustPlatform.buildRustPackage, Go: buildGoModule, Python: python3Packages.buildPythonApplication\n}}\n",
            rel = ctx.rel(&file).display()
        ),
    )?;
    println!(
        " no flake, nixpkgs entry or AppImage release. Wrote a starter: {}\n {}",
        bold(&ctx.rel(&file).display().to_string()),
        dim(&format!(
            "fill it in, then: mx flake add {}",
            ctx.rel(&file).display()
        ))
    );
    Ok(())
}

pub fn appimage_spec(url: &str, version: &str) -> Result<Spec> {
    step(&format!("downloading {url} to get its hash"));
    let out = crate::progress::nix_build(
        "downloading",
        nix().args(["store", "prefetch-file", "--json", url]),
    )?;
    let json: serde_json::Value = serde_json::from_str(&out)?;
    let mut s = Spec::nixpkgs();
    s.source = "appimage".into();
    s.url = Some(url.to_string());
    s.hash = json["hash"].as_str().map(String::from);
    s.version = Some(version.to_string()).filter(|v| !v.is_empty());
    Ok(s)
}

/// ./thing.nix -> packages/custom/<name>.nix; ./dir with flake.nix -> flakes/<name>/
fn add_local(
    ctx: &Ctx,
    path: &Path,
    profile: Option<String>,
    name: Option<String>,
    packages: &[String],
) -> Result<()> {
    let path = std::fs::canonicalize(path)?;
    if path.is_dir() {
        if !path.join("flake.nix").exists() {
            bail!(
                "{} has no flake.nix (for a single package file, pass the .nix file)",
                path.display()
            );
        }
        let r = format!("path:{}", path.display());
        let Probe::Flake { pkgs, .. } = probe(&r)? else {
            bail!("{} has no flake.nix", path.display())
        };
        let pkgs = pick_packages(&r, pkgs, packages)?;
        let input = name.clone().unwrap_or_else(|| {
            if pkgs.len() == 1 {
                pkgs[0].name.clone()
            } else {
                path.file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }
        });
        let dest = ctx.repo.join("flakes").join(&input);
        let inside = path.starts_with(&ctx.repo);
        let follows = follows_nixpkgs(&r);
        let items = pkgs
            .iter()
            .map(|p| {
                let app = if pkgs.len() == 1 {
                    name.clone().unwrap_or(p.name.clone())
                } else {
                    p.name.clone()
                };
                let mut s = Spec::nixpkgs();
                s.source = "flake".into();
                s.input = Some(input.clone()).filter(|i| *i != app);
                s.package = Some(p.attr.clone()).filter(|a| a != "default");
                (app, s)
            })
            .collect();
        let rel = if inside {
            path.strip_prefix(&ctx.repo).unwrap().to_path_buf()
        } else {
            dest.strip_prefix(&ctx.repo).unwrap().to_path_buf()
        };
        return ops::add_specs(ctx, items, profile, |s| {
            if !inside {
                copy_tree(s, &path, &dest)?;
            }
            ops::add_flake_input(s, &input, &format!("path:./{}", rel.display()), follows)
        });
    }
    if path.extension().is_none_or(|e| e != "nix") {
        bail!(
            "{} isn't a .nix file or a directory with a flake.nix",
            path.display()
        );
    }
    let app = name.unwrap_or_else(|| {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let dest = ctx.custom_path(&app);
    let same = std::fs::canonicalize(&dest).ok().as_deref() == Some(path.as_path());
    if dest.exists()
        && !same
        && std::fs::read(&dest)? != std::fs::read(&path)?
        && !ui::confirm(
            &format!(
                "{} exists and differs; replace it?",
                ctx.rel(&dest).display()
            ),
            false,
        )
    {
        bail!("cancelled");
    }
    let mut spec = Spec::nixpkgs();
    spec.source = "custom".into();
    ops::add_specs(ctx, vec![(app, spec)], profile, |s| {
        s.touch(dest.clone());
        if !same {
            std::fs::create_dir_all(dest.parent().unwrap())?;
            std::fs::copy(&path, &dest)?;
        }
        Ok(())
    })
}

/// Copy a local flake into nixos-config (no .git, build results or target/).
fn copy_tree(s: &mut ops::Session, from: &Path, to: &Path) -> Result<()> {
    for e in std::fs::read_dir(from)?.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n == ".git" || n == "target" || n == ".direnv" || n.starts_with("result") {
            continue;
        }
        let (src, dst) = (e.path(), to.join(&name));
        let ft = e.file_type()?;
        if ft.is_dir() {
            copy_tree(s, &src, &dst)?;
        } else if ft.is_file() {
            s.touch(dst.clone());
            std::fs::create_dir_all(to)?;
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Flake inputs in nixos-config and which catalog apps use them.
pub fn ls(ctx: &Ctx) -> Result<()> {
    let cat = Catalog::load(ctx.catalog_path())?;
    let out = capture(nix().args(["flake", "metadata", "--json"]).arg(&ctx.repo))?;
    let v: serde_json::Value = serde_json::from_str(&out)?;
    let nodes = &v["locks"]["nodes"];
    let Some(root) = nodes["root"]["inputs"].as_object() else {
        bail!("no inputs in flake.lock")
    };
    let mut t = ui::new_table(&["input", "from", "apps"]);
    for (input, node) in root {
        let node = node.as_str().unwrap_or(input);
        let o = &nodes[node]["original"];
        let from = match o["type"].as_str().unwrap_or("") {
            "github" => format!(
                "github:{}/{}",
                o["owner"].as_str().unwrap_or(""),
                o["repo"].as_str().unwrap_or("")
            ),
            "path" => format!("path:{}", o["path"].as_str().unwrap_or("")),
            _ => o["url"].as_str().unwrap_or("").to_string(),
        };
        let apps: Vec<String> = cat
            .all_apps()
            .into_iter()
            .filter(|a| cat.spec(a).flake_input(a).as_deref() == Some(input))
            .collect();
        t.add_row(vec![
            Cell::new(input).add_attribute(Attribute::Bold),
            Cell::new(from),
            Cell::new(if apps.is_empty() {
                dim("— (kept; used by modules or unused)")
            } else {
                apps.join(", ")
            }),
        ]);
    }
    println!("{t}");
    Ok(())
}
