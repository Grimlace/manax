//! NixOS modules as apps: `source = "nixos"` with a module from a flake input, the
//! options it turns on, and [apps.<name>.settings].
//!
//! - `add`: `mx flake add <url> --module`: pick the module, find its `enable` options
//! - `set`: `mx set <app> [option] [value]`: list, show or change its settings
use crate::ctx::Ctx;
use crate::files::Spec;
use crate::flake::repo_name;
use crate::ops::{self, Session};
use crate::progress;
use crate::sys::nix;
use crate::ui::{self, bold, dim, note, step};
use anyhow::{Context, Result, bail};
use comfy_table::{Attribute, Cell};
use std::path::Path;

fn nix_string(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_default()
        .replace("${", "\\${")
}

/// `nix eval --json` of an expression with your nixos-config and the host's system,
/// with the progress box (fetching the input can take a moment).
fn eval_json(ctx: &Ctx, title: &str, body: &str) -> Result<serde_json::Value> {
    let expr = format!(
        "let repo = builtins.getFlake {}; sys = repo.nixosConfigurations.{}; lib = sys.pkgs.lib; in {body}",
        nix_string(&ctx.repo.display().to_string()),
        nix_string(&ctx.host),
    );
    let out = progress::nix_build(
        title,
        nix().args(["eval", "--impure", "--json", "--expr", &expr]),
    )?;
    serde_json::from_str(&out).context("reading nix eval output")
}

/// The flake input in flake.nix that already points at `url`, if any.
fn existing_input(repo: &Path, url: &str) -> Option<String> {
    let text = std::fs::read_to_string(repo.join("flake.nix")).ok()?;
    let quoted = format!("\"{url}\"");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines
        .iter()
        .position(|l| !l.starts_with('#') && l.contains(&quoted) && l.contains("url"))?;
    let name_of = |l: &str| {
        l.split(['.', ' ', '='])
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    };
    // `name.url = "..."` or `name = { url = "..."; ... }` on one line
    let name = name_of(lines[at]);
    if !name.is_empty() && name != "url" {
        return Some(name);
    }
    // `url = "...";` inside a multi-line `name = {`
    let open = lines[..at].iter().rposition(|l| l.ends_with('{'))?;
    let name = name_of(lines[open]);
    (!name.is_empty() && name != "inputs").then_some(name)
}

/// .nix files in nixos-config (outside manax's own block) that import this module already.
fn imported_in(repo: &Path, input: &str, module: &str) -> Vec<String> {
    let needle = format!("{input}.nixosModules.{module}");
    let mut found = vec![];
    let mut stack = vec![repo.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "result" {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if name.ends_with(".nix")
                && std::fs::read_to_string(&p).is_ok_and(|t| {
                    t.lines()
                        .any(|l| !l.trim_start().starts_with('#') && l.contains(&needle))
                })
            {
                found.push(p.strip_prefix(repo).unwrap_or(&p).display().to_string());
            }
        }
    }
    found.sort();
    found
}

/// The `enable` options a module declares (under programs, services, ...).
fn enable_options(ctx: &Ctx, src: &str, module: &str) -> Result<Vec<String>> {
    let body = format!(
        "let
          src = {src};
          ext = sys.extendModules {{ modules = [ {{ _file = \"manax-probe\"; imports = [ src.nixosModules.{m} ]; }} ]; }};
          fromSrc = o: builtins.any (d: d == \"manax-probe\" || lib.hasPrefix (toString src.outPath) (toString d))
            (o.declarations or [ ]);
        in builtins.concatMap (ns:
          builtins.concatMap (n:
            let o = ext.options.${{ns}}.${{n}}; in
            if builtins.isAttrs o && !(lib.isOption o) && o ? enable && lib.isOption o.enable && fromSrc o.enable
            then [ \"${{ns}}.${{n}}.enable\" ] else [ ])
          (builtins.attrNames (ext.options.${{ns}} or {{ }})))
          [ \"programs\" \"services\" \"hardware\" \"virtualisation\" \"security\" ]",
        m = nix_string(module),
    );
    let v = eval_json(ctx, "reading the module's options", &body)?;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect())
}

/// `mx flake add <url> --module [name]`
#[allow(clippy::too_many_arguments)]
pub fn add(
    ctx: &Ctx,
    url: &str,
    modules: &[String],
    wanted: Option<&str>,
    name: Option<String>,
    profile: Option<String>,
    follows: bool,
    yes: bool,
) -> Result<()> {
    if modules.is_empty() {
        bail!("{url} has no NixOS modules (nixosModules)");
    }
    let module = match wanted.filter(|w| !w.is_empty()) {
        Some(w) => {
            if !modules.iter().any(|m| m == w) {
                bail!(
                    "{url} has no nixosModules.{w}; it has: {}",
                    modules.join(", ")
                );
            }
            w.to_string()
        }
        None if modules.len() == 1 => modules[0].clone(),
        None => {
            // `default` is usually another name for one of the others
            let rows: Vec<Vec<String>> = modules.iter().map(|m| vec![m.clone()]).collect();
            if yes || !ui::interactive() {
                modules
                    .iter()
                    .find(|m| *m == "default")
                    .cloned()
                    .with_context(|| {
                        format!(
                            "{url} has several modules ({}); pick one with --module <name>",
                            modules.join(", ")
                        )
                    })?
            } else {
                modules[ui::pick(
                    &format!("{url} has several NixOS modules; which?"),
                    &["module"],
                    &rows,
                    false,
                )?[0]]
                    .clone()
            }
        }
    };
    let have = existing_input(&ctx.repo, url);
    let input = have
        .clone()
        .or_else(|| name.clone())
        .unwrap_or_else(|| repo_name(url));
    let app = name.unwrap_or_else(|| {
        if module == "default" || module == "nixos" {
            repo_name(url)
        } else {
            module.clone()
        }
    });
    if let Some(h) = &have {
        note(&format!(
            "using the flake input '{h}' that already points at {url}"
        ));
    }
    let places = imported_in(&ctx.repo, &input, &module);
    if !places.is_empty() {
        bail!(
            "{} already imports {input}.nixosModules.{module}, and a module can't be imported twice.\n\
             To let manax manage it, delete that import there first (and move its settings to\n\
             `mx set {app} <option> <value>` after adding), then run this again.",
            places.join(", ")
        );
    }

    // where to read the module from: the input you already have, or the URL
    let src = match &have {
        Some(h) => format!("repo.inputs.{}", nix_string(h)),
        None => format!("builtins.getFlake {}", nix_string(url)),
    };
    let found = enable_options(ctx, &src, &module).unwrap_or_else(|e| {
        note(&format!("couldn't read the module's options ({e:#})"));
        vec![]
    });
    let enable = match found.len() {
        0 => {
            note(
                "no `enable` option found: the module is imported as it is; set options with `mx set`",
            );
            vec![]
        }
        1 => found,
        _ if yes || !ui::interactive() => found,
        _ => {
            let rows: Vec<Vec<String>> = found.iter().map(|o| vec![o.clone()]).collect();
            let picked = ui::pick("turn on which?", &["option"], &rows, true)?;
            picked.into_iter().map(|i| found[i].clone()).collect()
        }
    };
    let spec = Spec {
        source: "nixos".into(),
        input: Some(input.clone()).filter(|i| *i != app),
        module: Some(module),
        enable,
        ..Default::default()
    };
    let url = url.to_string();
    ops::add_specs(ctx, vec![(app.clone(), spec)], profile, |s| {
        if have.is_some() {
            Ok(())
        } else {
            ops::add_flake_input(s, &input, &url, follows)
        }
    })?;
    println!(
        "{}",
        dim(&format!(
            "its options: mx set {app}    change one: mx set {app} <option> <value>"
        ))
    );
    Ok(())
}

struct Opt {
    name: String,
    kind: String,
    default: Option<serde_json::Value>,
    about: String,
}

/// Asks nix about an app's options, in the host's config (plus the module, when manax
/// doesn't import it yet).
/// - `candidates`: option paths to check; `valid[i]` says whether each is something you
///   can set (an option, or a path inside one, like `settings.foo` of a freeform option)
/// - `opts`: every option under the first valid candidate, or under `fallback`
fn query(
    ctx: &Ctx,
    app: &str,
    spec: &Spec,
    imported: bool,
    candidates: &[String],
    fallback: Option<&str>,
) -> Result<(Vec<bool>, Vec<Opt>)> {
    let list = |xs: &[String]| {
        xs.iter()
            .map(|x| nix_string(x))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let cfg = match &spec.module {
        Some(m) => format!(
            "if {imported} then sys else sys.extendModules {{ modules = [ {{ _file = \"manax\"; imports = [ repo.inputs.{input}.nixosModules.{m} ]; }} ]; }}",
            input = nix_string(&spec.flake_input(app).unwrap_or_default()),
            m = nix_string(m),
        ),
        None => "sys".into(),
    };
    let fallback = fallback.map(|f| f.trim_end_matches('.').to_string());
    let body = format!(
        "let
          cfg = {cfg};
          path = lib.splitString \".\";
          settable = p:
            let go = o: ks:
              if lib.isOption o then true
              else if ks == [ ] || !(builtins.isAttrs o) || !(o ? ${{builtins.head ks}}) then false
              else go o.${{builtins.head ks}} (builtins.tail ks);
            in go cfg.options (path p);
          candidates = [ {candidates} ];
          valid = map settable candidates;
          good = builtins.filter settable candidates;
          under = if good != [ ] then builtins.head good else {fallback};
          simple = v: builtins.isBool v || builtins.isInt v || builtins.isFloat v || builtins.isString v
            || (builtins.isList v && builtins.all simple v);
          show = o:
            if o ? defaultText then (o.defaultText.text or o.defaultText)
            else if o ? default then
              (let d = builtins.tryEval o.default; in if d.success && simple d.value then d.value else null)
            else null;
          text = d: if builtins.isString d then d else d.text or \"\";
          opts = if under == null then [ ] else
            lib.collect lib.isOption (lib.attrByPath (path under) {{ }} cfg.options);
        in {{
          inherit valid;
          opts = map (o: {{
            name = lib.concatStringsSep \".\" o.loc;
            type = o.type.description or \"\";
            default = show o;
            about = text (o.description or \"\");
          }}) opts;
        }}",
        candidates = list(candidates),
        fallback = fallback.map(|f| nix_string(&f)).unwrap_or("null".into()),
    );
    let v = eval_json(ctx, &format!("reading the options of {app}"), &body)?;
    let valid = v["valid"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| b.as_bool().unwrap_or(false))
        .collect();
    let opts = v["opts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| Opt {
            name: o["name"].as_str().unwrap_or("").to_string(),
            kind: o["type"].as_str().unwrap_or("").to_string(),
            default: Some(o["default"].clone()).filter(|d| !d.is_null()),
            about: o["about"]
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect();
    Ok((valid, opts))
}

fn json_short(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// A value typed on the command line: TOML (true, 3, "x", ["a", "b"]), else a string.
fn parse_value(s: &str) -> toml_edit::Value {
    s.parse::<toml_edit::Value>()
        .unwrap_or_else(|_| toml_edit::Value::from(s))
}

/// What `option` can mean: relative to the app first (`systemd.enable` ->
/// `programs.foo.systemd.enable`), then as a full path.
fn candidates(ns: Option<&str>, option: &str) -> Vec<String> {
    let mut c = vec![];
    if let Some(ns) = ns
        && !option.starts_with(ns)
    {
        c.push(format!("{ns}{option}"));
    }
    c.push(option.to_string());
    c
}

/// option, type, value set by manax, default, about
type Row = (String, String, Option<String>, String, String);

fn print_table(app: &str, spec: &Spec, opts: &[Opt]) {
    let prefix = spec.namespace().unwrap_or_default();
    let current = |name: &str| -> Option<String> {
        spec.settings
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.to_string().trim().to_string())
            .or_else(|| spec.enable.iter().any(|e| e == name).then(|| "true".into()))
    };
    // fit the terminal: no wrapping
    let rows: Vec<Row> = opts
        .iter()
        .map(|o| {
            (
                o.name.strip_prefix(&prefix).unwrap_or(&o.name).to_string(),
                ui::truncate(&o.kind, 18),
                current(&o.name),
                ui::truncate(&o.default.as_ref().map(json_short).unwrap_or_default(), 24),
                o.about.clone(),
            )
        })
        .collect();
    let w = |f: &dyn Fn(&Row) -> usize, min: usize| rows.iter().map(f).max().unwrap_or(0).max(min);
    let used = w(&|r| r.0.chars().count(), 6)
        + w(&|r| r.1.chars().count(), 4)
        + w(
            &|r| {
                r.2.as_ref()
                    .map_or(r.3.chars().count(), |v| v.chars().count())
            },
            5,
        )
        + 13;
    let term = ui::width();
    // descriptions only when they fit on one line (`mx set <app> <option>` shows them in full)
    let about_w = term.saturating_sub(used);
    let about = about_w >= 20;
    let mut t = ui::new_table(if about {
        &["option", "type", "value", "about"][..]
    } else {
        &["option", "type", "value"][..]
    });
    for (name, kind, cur, default, text) in rows {
        let mut row = vec![
            Cell::new(name),
            Cell::new(kind),
            match cur {
                Some(v) => Cell::new(v).add_attribute(Attribute::Bold),
                None => Cell::new(dim(&default)),
            },
        ];
        if about {
            row.push(Cell::new(dim(&ui::truncate(&text, about_w))));
        }
        t.add_row(row);
    }
    println!("{t}");
    println!(
        "{}",
        dim(&format!(
            "bold = set by manax, dim = default. One in full: mx set {app} <option>   change: mx set {app} <option> <value>"
        ))
    );
}

/// `mx set <app> [option] [value] [--unset]`
pub fn set(
    ctx: &Ctx,
    app: &str,
    option: Option<&str>,
    value: Option<&str>,
    unset: bool,
) -> Result<()> {
    let mut s = Session::open(ctx)?;
    if !s.cat.has_app(app) {
        bail!("'{app}' isn't in the catalog");
    }
    let mut spec = s.cat.spec(app);
    if spec.source != "nixos" {
        bail!(
            "settings are for NixOS-option apps (source = \"nixos\"); {app} is {}",
            spec.source
        );
    }
    // the config nix reads already imports the module when the app is installed
    let imported = s.host.wants(&s.cat, app);
    let ns = spec.namespace();

    // a setting manax already has can always be unset, even if the option is gone
    if unset
        && let Some(o) = option
        && let Some(k) = candidates(ns.as_deref(), o)
            .into_iter()
            .find(|c| spec.settings.iter().any(|(k, _)| k == c))
    {
        spec.set_setting(&k, None);
        s.msg(format!("{app}: unset {k}"));
        s.cat.set_spec(app, &spec);
        step(&format!("unsetting {k} for {app}"));
        return s.finish();
    }

    let Some(option) = option else {
        if ns.is_none() {
            bail!(
                "{app} turns on no `enable` option, so manax can't tell where its options are; \
                 give a full path: mx set {app} programs.foo.bar"
            );
        }
        let (_, opts) = query(ctx, app, &spec, imported, &[], ns.as_deref())?;
        if opts.is_empty() {
            bail!(
                "no options under {}",
                ns.unwrap_or_default().trim_end_matches('.')
            );
        }
        print_table(app, &spec, &opts);
        return Ok(());
    };

    let cands = candidates(ns.as_deref(), option);
    let (valid, opts) = query(ctx, app, &spec, imported, &cands, None)?;
    let Some(full) = cands
        .iter()
        .zip(&valid)
        .find(|(_, ok)| **ok)
        .map(|(c, _)| c.clone())
    else {
        bail!(
            "no option {} (all of them: mx set {app})",
            cands.join(" or ")
        );
    };

    if unset {
        note(&format!("{full} isn't set by manax"));
        return Ok(());
    }
    let Some(value) = value else {
        // show one option, or the ones under a sub-path (`mx set dux-shell systemd`)
        match opts.iter().find(|o| o.name == full) {
            Some(o) => {
                println!("{}", bold(&o.name));
                println!("  type     {}", o.kind);
                if let Some(d) = &o.default {
                    println!("  default  {}", json_short(d));
                }
                if let Some((_, v)) = spec.settings.iter().find(|(k, _)| *k == o.name) {
                    println!("  set to   {}", bold(v.to_string().trim()));
                } else if spec.enable.contains(&o.name) {
                    println!("  set to   {}", bold("true"));
                }
                if !o.about.is_empty() {
                    println!("\n  {}", o.about);
                }
            }
            None if !opts.is_empty() => print_table(app, &spec, &opts),
            None => println!(
                "{full}: a path inside an option; set it with mx set {app} {option} <value>"
            ),
        }
        return Ok(());
    };
    let v = parse_value(value);
    let shown = v.to_string().trim().to_string();
    spec.set_setting(&full, Some(v));
    s.msg(format!("{app}: {full} = {shown}"));
    s.cat.set_spec(app, &spec);
    step(&format!("{full} = {shown}"));
    s.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_existing_input() {
        let dir = std::env::temp_dir().join(format!("manax-nixmod-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("flake.nix"),
            "{\n  inputs = {\n    # dms.url = \"github:x/old\";\n    dms = {\n      url = \"github:duxlabs-dev/dux-shell\";\n    };\n    helium.url = \"github:a/helium\";\n  };\n}\n",
        )
        .unwrap();
        assert_eq!(
            existing_input(&dir, "github:a/helium").as_deref(),
            Some("helium")
        );
        assert_eq!(existing_input(&dir, "github:x/old"), None);
        assert_eq!(
            existing_input(&dir, "github:duxlabs-dev/dux-shell").as_deref(),
            Some("dms")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn values() {
        assert_eq!(parse_value("true").as_bool(), Some(true));
        assert_eq!(parse_value("3").as_integer(), Some(3));
        assert_eq!(parse_value("hello world").as_str(), Some("hello world"));
        assert_eq!(parse_value("\"x\"").as_str(), Some("x"));
        assert_eq!(
            parse_value("[\"a\", \"b\"]").as_array().map(|a| a.len()),
            Some(2)
        );
    }
}
