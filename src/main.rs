mod appimage;
mod apsrc;
mod clean;
mod cli;
mod ctx;
mod diff;
mod disk;
mod files;
mod flake;
mod flatpak;
mod itself;
mod nixmod;
mod ops;
mod progress;
mod scan;
mod skill;
mod sys;
mod ui;

use clap::{CommandFactory, Parser};
use cli::{AppimageCmd, Cli, Cmd, CompShell, FlakeCmd, FlatpakCmd, NameKind, ProfileCmd, SkillCmd};

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        eprintln!("{} {e:#}", ui::red("error:"));
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> anyhow::Result<()> {
    if let Cmd::Diff {
        label,
        before,
        after,
        state,
    } = &cli.cmd
    {
        diff::summarize(label, before, after, state);
        return Ok(());
    }
    if let Cmd::Build { installable } = &cli.cmd {
        let out = progress::nix_build(
            installable,
            sys::nix()
                .args(["build", "--no-link", "--print-out-paths"])
                .args(installable.split_whitespace()),
        )?;
        print!("{out}");
        return Ok(());
    }
    // these need no nixos-config (the AppImage watcher runs `ap sync` from systemd)
    match &cli.cmd {
        Cmd::Skill {
            cmd: SkillCmd::Install,
        } => return skill::install(),
        Cmd::Skill {
            cmd: SkillCmd::Uninstall,
        } => return skill::uninstall(),
        Cmd::Skill {
            cmd: SkillCmd::Status,
        } => return skill::status(),
        Cmd::HelpMd => {
            skill::help_md();
            return Ok(());
        }
        Cmd::Appimage {
            cmd: AppimageCmd::Sync { quiet },
        } => return appimage::sync(*quiet),
        Cmd::Appimage {
            cmd: AppimageCmd::List,
        } => {
            appimage::ls();
            return Ok(());
        }
        Cmd::Appimage {
            cmd: AppimageCmd::Remove { names },
        } => {
            for n in names {
                let l = appimage::find(n).ok_or_else(|| {
                    anyhow::anyhow!("no AppImage called '{n}' in ~/AppImages (mx ap ls)")
                })?;
                appimage::remove(&l)?;
                println!("{} removed {}", ui::green("✓"), l.file.display());
            }
            return Ok(());
        }
        Cmd::Flatpak {
            cmd: FlatpakCmd::Search { query },
        } => {
            let cat = ctx::Ctx::new(cli.repo.clone(), cli.host.clone(), true)
                .ok()
                .and_then(|c| files::Catalog::load(c.catalog_path()).ok());
            let ids: Vec<String> = cat
                .map(|c| c.all_apps().iter().filter_map(|a| c.spec(a).id).collect())
                .unwrap_or_default();
            return flatpak::print_search(&query.join(" "), &|id| ids.iter().any(|x| x == id));
        }
        _ => {}
    }
    // needs no nixos-config either; with one, apps are grouped by profile
    if let Cmd::Disk {
        dir,
        largest,
        depth,
        top,
    } = &cli.cmd
    {
        disk::use_sudo_user_home();
        let layout = if *largest {
            disk::Layout::Largest {
                lines: top.unwrap_or_else(disk::screen_lines),
            }
        } else {
            disk::Layout::Levels {
                depth: depth.unwrap_or(3),
                top: top.unwrap_or(6),
            }
        };
        return disk::run(dir.clone(), layout);
    }
    if let Cmd::Clean {
        keep,
        keep_since,
        roots,
        optimise,
        dry,
        yes,
    } = &cli.cmd
    {
        return clean::run_clean(clean::Opts {
            keep: *keep,
            keep_since: keep_since.clone(),
            roots: *roots,
            optimise: *optimise,
            dry: *dry || cli.no_apply,
            yes: *yes,
        });
    }
    if let Cmd::Completions { shell } = cli.cmd {
        print!("{}", completions(shell));
        return Ok(());
    }
    let ctx = ctx::Ctx::new(cli.repo, cli.host, cli.no_apply)?;
    match cli.cmd {
        Cmd::List { profile, installed } => ops::list(&ctx, profile, installed),
        Cmd::Add(a) => ops::add(&ctx, a),
        Cmd::Install { apps } => ops::install(&ctx, &apps),
        Cmd::Uninstall { apps } => ops::uninstall(&ctx, &apps),
        Cmd::Remove { apps } => ops::remove(&ctx, &apps),
        Cmd::Flake {
            cmd:
                FlakeCmd::Add {
                    thing,
                    profile,
                    name,
                    packages,
                    module,
                    yes,
                },
        } => flake::add(&ctx, &thing, profile, name, &packages, module, yes),
        Cmd::Flake {
            cmd: FlakeCmd::Show { thing },
        } => flake::show(&thing),
        Cmd::Flake {
            cmd: FlakeCmd::List,
        } => flake::ls(&ctx),
        Cmd::Flatpak {
            cmd: FlatpakCmd::Add { name, profile },
        } => ops::flatpak_add(&ctx, &name, profile),
        Cmd::Flatpak {
            cmd: FlatpakCmd::List,
        } => ops::flatpak_list(&ctx),
        Cmd::Flatpak {
            cmd: FlatpakCmd::Remove { names },
        } => ops::remove(&ctx, &names),
        Cmd::Appimage {
            cmd:
                AppimageCmd::Keep {
                    name,
                    source,
                    profile,
                },
        } => ops::appimage_keep(&ctx, &name, source.as_deref(), profile),
        Cmd::Flatpak { .. } | Cmd::Appimage { .. } | Cmd::Skill { .. } | Cmd::HelpMd => {
            unreachable!()
        }
        Cmd::Mv { app, profile } => ops::mv(&ctx, &app, &profile),
        Cmd::Enable { profiles } => ops::enable(&ctx, &profiles, true, &[]),
        Cmd::Disable { profiles, keep } => ops::enable(&ctx, &profiles, false, &keep),
        Cmd::Profile {
            cmd: ProfileCmd::Add { name, description },
        } => ops::profile_add(&ctx, &name, description.as_deref()),
        Cmd::Profile {
            cmd: ProfileCmd::Rm { name },
        } => ops::profile_rm(&ctx, &name),
        Cmd::Info { app } => ops::info(&ctx, &app),
        Cmd::Set {
            app,
            option,
            value,
            unset,
        } => nixmod::set(&ctx, &app, option.as_deref(), value.as_deref(), unset),
        Cmd::Search { query } => ops::search(&ctx, &query),
        Cmd::Try { apps } => ops::try_apps(&ctx, &apps),
        Cmd::Ignore { names, undo } => ops::ignore(&ctx, &names, undo),
        Cmd::Rebuild { mode } => ops::rebuild_cmd(&ctx, mode),
        Cmd::Update { inputs } => ops::update(&ctx, &inputs),
        Cmd::Undo => ops::undo(&ctx),
        Cmd::Names { kind } => ops::names(&ctx, matches!(kind, NameKind::Apps)),
        Cmd::Completions { .. } | Cmd::Disk { .. } | Cmd::Clean { .. } => unreachable!(),
        Cmd::Diff { .. } => unreachable!(),
        Cmd::Build { .. } => unreachable!(),
    }
}

// Subcommands whose positional arguments are app / profile names.
const APP_CMDS: &str = "add adopt install i uninstall un remove rm forget mv info try ignore";
const PROFILE_CMDS: &str = "list ls enable disable";

/// The program answers to both names.
const NAMES: [&str; 2] = ["manax", "mx"];

/// Completions for `manax` and `mx`: clap's static ones, plus app/profile names read live
/// from the catalog.
fn completions(shell: CompShell) -> String {
    match shell {
        // one #compdef file; the second name just reuses it
        CompShell::Zsh => {
            completions_for(shell, "manax").replacen("#compdef manax", "#compdef manax mx", 1)
        }
        _ => NAMES
            .iter()
            .map(|b| completions_for(shell, b))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn completions_for(shell: CompShell, bin: &str) -> String {
    let mut cmd = Cli::command();
    let mut buf = Vec::new();
    match shell {
        CompShell::Bash => {
            clap_complete::generate(clap_complete::Shell::Bash, &mut cmd, bin, &mut buf)
        }
        CompShell::Fish => {
            clap_complete::generate(clap_complete::Shell::Fish, &mut cmd, bin, &mut buf)
        }
        CompShell::Zsh => {
            clap_complete::generate(clap_complete::Shell::Zsh, &mut cmd, bin, &mut buf)
        }
        CompShell::Nushell => {
            clap_complete::generate(clap_complete_nushell::Nushell, &mut cmd, bin, &mut buf)
        }
    }
    let mut out = String::from_utf8(buf).unwrap_or_default();
    match shell {
        CompShell::Fish => {
            out.push_str(&format!(
                "\ncomplete -c {bin} -n '__fish_seen_subcommand_from {APP_CMDS}' -f -a '({bin} __names apps 2>/dev/null)'\n\
                 complete -c {bin} -n '__fish_seen_subcommand_from {PROFILE_CMDS}' -f -a '({bin} __names profiles 2>/dev/null)'\n"
            ));
        }
        CompShell::Bash => {
            let apps = APP_CMDS.replace(' ', "|");
            let profiles = PROFILE_CMDS.replace(' ', "|");
            out.push_str(&format!(
                r#"
_{bin}_names() {{
    local cur=${{COMP_WORDS[COMP_CWORD]}}
    if (( COMP_CWORD >= 2 )) && [[ $cur != -* ]]; then
        case ${{COMP_WORDS[1]}} in
            {apps}) COMPREPLY=($(compgen -W "$({bin} __names apps 2>/dev/null)" -- "$cur")); return ;;
            {profiles}) COMPREPLY=($(compgen -W "$({bin} __names profiles 2>/dev/null)" -- "$cur")); return ;;
        esac
    fi
    _{bin} "$@"
}}
complete -F _{bin}_names -o bashdefault -o default {bin}
"#
            ));
        }
        CompShell::Nushell => {
            out = nushell_dynamic(&out, bin);
        }
        CompShell::Zsh => {}
    }
    out
}

/// Point nushell's positional app/profile arguments at live completers. Each name gets its
/// own module so the two scripts can live in one file.
fn nushell_dynamic(script: &str, bin: &str) -> String {
    let mut out = String::new();
    let mut current = String::new();
    let (apps_c, profiles_c) = (
        format!("nu-complete {bin} apps"),
        format!("nu-complete {bin} profiles"),
    );
    for line in script.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(&format!("export extern \"{bin} ")) {
            current = rest.split('"').next().unwrap_or("").to_string();
        }
        let completer = if APP_CMDS.split(' ').any(|c| c == current) {
            Some(&apps_c)
        } else if PROFILE_CMDS.split(' ').any(|c| c == current) {
            Some(&profiles_c)
        } else {
            None
        };
        let mut l = line.to_string();
        if let Some(c) = completer {
            for arg in ["apps", "app", "profiles", "profile", "names"] {
                for (pat, rep) in [
                    (
                        format!("...{arg}: string"),
                        format!("...{arg}: string@\"{c}\""),
                    ),
                    (format!("{arg}: string"), format!("{arg}: string@\"{c}\"")),
                    (format!("{arg}?: string"), format!("{arg}?: string@\"{c}\"")),
                ] {
                    if l.trim_start().starts_with(&pat) && !l.contains('@') {
                        l = l.replacen(&pat, &rep, 1);
                    }
                }
            }
            // `mx mv <app> <profile>`: the second argument is a profile
            if current == "mv"
                && l.trim_start()
                    .starts_with(&format!("profile: string@\"{apps_c}\""))
            {
                l = l.replace(&apps_c, &profiles_c);
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    let defs = format!(
        "  def \"{apps_c}\" [] {{ ^{bin} __names apps | lines }}\n  def \"{profiles_c}\" [] {{ ^{bin} __names profiles | lines }}\n"
    );
    let module = format!("{bin}_completions");
    out = out
        .replace("module completions {", &format!("module {module} {{"))
        .replace("use completions *", &format!("use {module} *"));
    match out.find(&format!("module {module} {{\n")) {
        Some(i) => {
            let at = i + format!("module {module} {{\n").len();
            out.insert_str(at, &format!("\n{defs}"));
        }
        None => out.push_str(&defs),
    }
    out
}
