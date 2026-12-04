mod cli;
mod ctx;
mod diff;
mod files;
mod ops;
mod scan;
mod sys;
mod ui;

use clap::{CommandFactory, Parser};
use cli::{Cli, Cmd, CompShell, NameKind, ProfileCmd};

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
    if let Cmd::Completions { shell } = cli.cmd {
        print!("{}", completions(shell));
        return Ok(());
    }
    let ctx = ctx::Ctx::new(cli.repo, cli.host, cli.no_apply)?;
    match cli.cmd {
        Cmd::List { profile, installed } => ops::list(&ctx, profile, installed),
        Cmd::Add(a) => ops::add(&ctx, a),
        Cmd::Install { apps } => ops::install(&ctx, &apps),
        Cmd::Rm { apps } => ops::rm(&ctx, &apps),
        Cmd::Forget { apps } => ops::forget(&ctx, &apps),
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
        Cmd::Search { query } => ops::search(&ctx, &query),
        Cmd::Try { apps } => ops::try_apps(&ctx, &apps),
        Cmd::Ignore { names, undo } => ops::ignore(&ctx, &names, undo),
        Cmd::Rebuild { mode } => ops::rebuild_cmd(&ctx, mode),
        Cmd::Update { inputs } => ops::update(&ctx, &inputs),
        Cmd::Undo => ops::undo(&ctx),
        Cmd::Names { kind } => ops::names(&ctx, matches!(kind, NameKind::Apps)),
        Cmd::Completions { .. } => unreachable!(),
        Cmd::Diff { .. } => unreachable!(),
    }
}

// Subcommands whose positional arguments are app / profile names.
const APP_CMDS: &str = "add adopt install i rm uninstall remove forget mv info try ignore";
const PROFILE_CMDS: &str = "list ls enable disable";

/// clap's static completions, plus app/profile names read live from the catalog.
fn completions(shell: CompShell) -> String {
    let mut cmd = Cli::command();
    let mut buf = Vec::new();
    match shell {
        CompShell::Bash => {
            clap_complete::generate(clap_complete::Shell::Bash, &mut cmd, "pkg", &mut buf)
        }
        CompShell::Fish => {
            clap_complete::generate(clap_complete::Shell::Fish, &mut cmd, "pkg", &mut buf)
        }
        CompShell::Zsh => {
            clap_complete::generate(clap_complete::Shell::Zsh, &mut cmd, "pkg", &mut buf)
        }
        CompShell::Nushell => {
            clap_complete::generate(clap_complete_nushell::Nushell, &mut cmd, "pkg", &mut buf)
        }
    }
    let mut out = String::from_utf8(buf).unwrap_or_default();
    match shell {
        CompShell::Fish => {
            out.push_str(&format!(
                "\ncomplete -c pkg -n '__fish_seen_subcommand_from {APP_CMDS}' -f -a '(pkg __names apps 2>/dev/null)'\n\
                 complete -c pkg -n '__fish_seen_subcommand_from {PROFILE_CMDS}' -f -a '(pkg __names profiles 2>/dev/null)'\n"
            ));
        }
        CompShell::Bash => {
            let apps = APP_CMDS.replace(' ', "|");
            let profiles = PROFILE_CMDS.replace(' ', "|");
            out.push_str(&format!(
                r#"
_pkg_names() {{
    local cur=${{COMP_WORDS[COMP_CWORD]}}
    if (( COMP_CWORD >= 2 )) && [[ $cur != -* ]]; then
        case ${{COMP_WORDS[1]}} in
            {apps}) COMPREPLY=($(compgen -W "$(pkg __names apps 2>/dev/null)" -- "$cur")); return ;;
            {profiles}) COMPREPLY=($(compgen -W "$(pkg __names profiles 2>/dev/null)" -- "$cur")); return ;;
        esac
    fi
    _pkg "$@"
}}
complete -F _pkg_names -o bashdefault -o default pkg
"#
            ));
        }
        CompShell::Nushell => {
            out = nushell_dynamic(&out);
        }
        CompShell::Zsh => {}
    }
    out
}

/// Point nushell's positional app/profile arguments at live completers.
fn nushell_dynamic(script: &str) -> String {
    let mut out = String::new();
    let mut current = String::new();
    for line in script.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("export extern \"pkg ") {
            current = rest.split('"').next().unwrap_or("").to_string();
        }
        let completer = if APP_CMDS.split(' ').any(|c| c == current) {
            Some("nu-complete pkg apps")
        } else if PROFILE_CMDS.split(' ').any(|c| c == current) {
            Some("nu-complete pkg profiles")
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
            // `pkg mv <app> <profile>`: the second argument is a profile
            if current == "mv"
                && l.trim_start()
                    .starts_with("profile: string@\"nu-complete pkg apps\"")
            {
                l = l.replace("nu-complete pkg apps", "nu-complete pkg profiles");
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    let defs = "  def \"nu-complete pkg apps\" [] { ^pkg __names apps | lines }\n  def \"nu-complete pkg profiles\" [] { ^pkg __names profiles | lines }\n";
    match out.find("module completions {\n") {
        Some(i) => {
            let at = i + "module completions {\n".len();
            out.insert_str(at, &format!("\n{defs}"));
        }
        None => out.push_str(defs),
    }
    out
}
