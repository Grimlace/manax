use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Manage NixOS apps by profile.
///
/// Every change edits your nixos-config (packages/catalog.toml and
/// hosts/<host>/packages.toml), rebuilds the system, and commits on success.
/// If the rebuild fails, the files are put back as they were.
#[derive(Parser)]
#[command(name = "manax", version, max_term_width = 100)]
pub struct Cli {
    /// nixos-config repo [default: ~/nixos-config, or `repo` in ~/.config/manax/config.toml]
    #[arg(long, global = true, env = "MANAX_REPO", value_name = "DIR")]
    pub repo: Option<PathBuf>,

    /// Host in hosts/<name> [default: this machine's hostname]
    #[arg(long, global = true, env = "MANAX_HOST", value_name = "NAME")]
    pub host: Option<String>,

    /// Only edit the config; apply later with `mx rebuild`
    #[arg(short = 'n', long, global = true)]
    pub no_apply: bool,

    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// List profiles and their apps, or one profile in detail
    #[command(visible_alias = "ls")]
    List {
        /// Profile to show in full (`none` = apps without a profile)
        profile: Option<String>,
        /// Only installed apps
        #[arg(short, long)]
        installed: bool,
    },

    /// Add an app to the catalog and install it (also: adopt an unprofiled app)
    #[command(visible_alias = "adopt")]
    Add(AddArgs),

    /// Install apps already in the catalog
    #[command(visible_alias = "i")]
    Install {
        #[arg(required = true)]
        apps: Vec<String>,
    },

    /// Uninstall apps but keep them in the catalog (to install again later)
    #[command(visible_alias = "un")]
    Uninstall {
        #[arg(required = true)]
        apps: Vec<String>,
    },

    /// Uninstall and delete from the catalog. Also removes anything `mx list` shows that
    /// manax didn't install: AppImages, flatpaks and `nix profile` installs made by hand
    #[command(visible_alias = "rm", alias = "forget")]
    Remove {
        #[arg(required = true)]
        apps: Vec<String>,
    },

    /// Apps from flakes, GitHub repos or .nix files you wrote
    Flake {
        #[command(subcommand)]
        cmd: FlakeCmd,
    },

    /// Flatpaks by short name (`sober` = org.vinegarhq.Sober)
    #[command(visible_alias = "fk")]
    Flatpak {
        #[command(subcommand)]
        cmd: FlatpakCmd,
    },

    /// AppImages in ~/AppImages (downloads are moved there and added to the app launcher)
    #[command(visible_alias = "ap")]
    Appimage {
        #[command(subcommand)]
        cmd: AppimageCmd,
    },

    /// Move an app to another profile (`none` = no profile); never changes what's installed
    Mv { app: String, profile: String },

    /// Turn profiles on: installs their apps (except ones you removed)
    Enable {
        #[arg(required = true)]
        profiles: Vec<String>,
    },

    /// Turn profiles off: uninstalls their apps
    Disable {
        #[arg(required = true)]
        profiles: Vec<String>,
        /// Apps of these profiles to keep installed
        #[arg(long, value_delimiter = ',', value_name = "APP,..")]
        keep: Vec<String>,
    },

    /// Create or delete profiles
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },

    /// Details about one app
    Info { app: String },

    /// Options of a NixOS-option app (a module, programs.*, services.*): list them, show one,
    /// or set one. The option is relative to the app (`systemd.enable`) or a full path.
    /// Values are TOML: true, 3, "text", ["a", "b"] (anything else is taken as text)
    Set {
        app: String,
        option: Option<String>,
        value: Option<String>,
        /// Stop setting it (back to the default)
        #[arg(long, conflicts_with = "value")]
        unset: bool,
    },

    /// Where the disk space goes: disks, the biggest folders, and what the Nix store holds
    #[command(visible_alias = "du")]
    Disk {
        /// Show this folder instead of every disk
        dir: Option<std::path::PathBuf>,
        /// Like dust: the biggest folders anywhere, however deep, instead of level by level
        #[arg(short, long)]
        largest: bool,
        /// Levels to show below each mount or the folder [default: 3]
        #[arg(short, long, conflicts_with = "largest")]
        depth: Option<usize>,
        /// Entries per folder [default: 6]; with --largest, lines in all [default: a screenful]
        #[arg(long)]
        top: Option<usize>,
    },

    /// Free disk space: old generations (keeping the newest), old profiles, Nix garbage.
    /// Shows what each step frees and asks first
    #[command(visible_alias = "gc")]
    Clean {
        /// Generations to keep per profile, newest first (the current one always stays)
        #[arg(short, long, default_value_t = 3)]
        keep: usize,
        /// Also keep generations younger than this (7d, 12h, 2w; 0 = no time window)
        #[arg(long, default_value = "7d")]
        keep_since: String,
        /// Also remove `result` links and direnv shells in your home that pin old builds
        #[arg(long)]
        roots: bool,
        /// Afterwards, deduplicate identical store files (nix-store --optimise; slow)
        #[arg(long)]
        optimise: bool,
        /// Only show what would be freed
        #[arg(long)]
        dry: bool,
        /// Clean all of it without asking (needed without a terminal)
        #[arg(short, long)]
        yes: bool,
    },

    /// Search nixpkgs (the same revision your system uses)
    #[command(visible_alias = "s")]
    Search {
        #[arg(required = true)]
        query: Vec<String>,
    },

    /// Open a shell with apps without installing them
    Try {
        #[arg(required = true)]
        apps: Vec<String>,
    },

    /// Hide things from the no-profile list (or show them again with --undo)
    Ignore {
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long)]
        undo: bool,
    },

    /// Rebuild the system from the config
    #[command(visible_alias = "r")]
    Rebuild {
        #[arg(value_enum, default_value_t = Mode::Switch)]
        mode: Mode,
    },

    /// Update flake inputs (all, or the ones named) and rebuild
    #[command(visible_alias = "up")]
    Update { inputs: Vec<String> },

    /// Revert the last manax change and rebuild
    Undo,

    /// Print shell completions
    Completions { shell: CompShell },

    /// Summary between two builds (debugging)
    #[command(name = "__diff", hide = true)]
    Diff {
        label: String,
        before: PathBuf,
        after: PathBuf,
        #[arg(default_value = "share/manax/state.json")]
        state: String,
    },

    /// Build something with the progress box (debugging)
    #[command(name = "__build", hide = true)]
    Build { installable: String },

    /// The agent skill (SKILL.md) that teaches coding agents to use manax
    Skill {
        #[command(subcommand)]
        cmd: SkillCmd,
    },

    /// Every command's help as markdown (for the skill)
    #[command(name = "__help-md", hide = true)]
    HelpMd,

    /// Names for shell completion
    #[command(name = "__names", hide = true)]
    Names { kind: NameKind },
}

#[derive(Args)]
pub struct AddArgs {
    /// App name (for nixpkgs apps: the attribute, e.g. `obs-studio`)
    pub app: String,

    /// Profile to put it in (a new name is created; in a terminal manax asks first). Left out: asked
    #[arg(short, long)]
    pub profile: Option<String>,

    /// nixpkgs attribute when it differs from the name, e.g. `wineWow64Packages.staging`
    #[arg(long, value_name = "ATTR", group = "src")]
    pub attr: Option<String>,

    /// From a flake: adds it to flake.nix inputs (e.g. github:owner/repo)
    #[arg(long, value_name = "URL", group = "src")]
    pub flake: Option<String>,

    /// From a flake input already in flake.nix
    #[arg(long, value_name = "NAME", group = "src")]
    pub input: Option<String>,

    /// Package of the flake [default: default]
    #[arg(long, value_name = "ATTR")]
    pub package: Option<String>,

    /// Flatpak app id, e.g. org.vinegarhq.Sober
    #[arg(long, value_name = "ID", group = "src")]
    pub flatpak: Option<String>,

    /// AppImage download URL
    #[arg(long, value_name = "URL", group = "src")]
    pub appimage: Option<String>,

    /// AppImage version label
    #[arg(long, requires = "appimage")]
    pub version: Option<String>,

    /// Install system-wide instead of in the app profile (for apps other services start via D-Bus)
    #[arg(long)]
    pub system: bool,

    /// A NixOS option to enable instead of a package, e.g. programs.steam.enable (repeatable)
    #[arg(long = "nixos", value_name = "OPTION", group = "src")]
    pub nixos: Vec<String>,

    /// Package built by packages/custom/<app>.nix
    #[arg(long, group = "src")]
    pub custom: bool,
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// Create a profile
    Add {
        name: String,
        #[arg(short, long)]
        description: Option<String>,
    },
    /// Delete a profile; its apps stay in the catalog without a profile
    Rm { name: String },
}

#[derive(ValueEnum, Clone, Copy, PartialEq)]
pub enum Mode {
    /// Build and activate now, and boot into it
    Switch,
    /// Activate on next boot
    Boot,
    /// Activate now, but don't boot into it
    Test,
    /// Only build (no sudo), to check it works
    Build,
    /// Only the app profile: fast, no sudo (apps that need NixOS are left as they are)
    Apps,
}

#[derive(ValueEnum, Clone, Copy)]
pub enum CompShell {
    Bash,
    Fish,
    Zsh,
    Nushell,
}

#[derive(ValueEnum, Clone, Copy)]
pub enum NameKind {
    Apps,
    Profiles,
}

#[derive(Subcommand)]
pub enum FlakeCmd {
    /// Add an app from: a flake URL (github:owner/repo, https://github.com/owner/repo, ...),
    /// a GitHub repo without a flake (uses nixpkgs or its AppImage release, or writes a
    /// starter file), a .nix file you wrote, or a directory with a flake.nix.
    /// Local files are copied into nixos-config.
    Add {
        thing: String,
        #[arg(short, long)]
        profile: Option<String>,
        /// App name [default: from the package]
        #[arg(long)]
        name: Option<String>,
        /// Package(s) of the flake to add, instead of being asked (repeatable)
        #[arg(long = "package", value_name = "ATTR")]
        packages: Vec<String>,
        /// Add one of its NixOS modules (nixosModules.<NAME>) instead of a package: imported,
        /// its `enable` option turned on, other options set with `mx set`
        #[arg(long, value_name = "NAME", num_args = 0..=1, default_missing_value = "")]
        module: Option<String>,
        /// Answer yes to its questions (use nixpkgs / the AppImage release when there's no flake)
        #[arg(short, long)]
        yes: bool,
    },
    /// What a flake offers, without adding anything
    Show { thing: String },
    /// Flake inputs in nixos-config and which apps use them
    #[command(visible_alias = "ls")]
    List,
}

#[derive(Subcommand)]
pub enum FlatpakCmd {
    /// Search Flathub
    #[command(visible_alias = "s")]
    Search {
        #[arg(required = true)]
        query: Vec<String>,
    },
    /// Add by short name or full id; asks when several apps share the name
    Add {
        name: String,
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Flatpaks in the catalog and installed by hand
    #[command(visible_alias = "ls")]
    List,
    /// Uninstall (from the catalog, or a flatpak installed by hand)
    #[command(visible_aliases = ["rm", "uninstall"])]
    Remove {
        #[arg(required = true)]
        names: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum AppimageCmd {
    /// AppImages in ~/AppImages
    #[command(visible_alias = "ls")]
    List,
    /// Move AppImage downloads to ~/AppImages and update launcher entries (the watcher runs this)
    Sync {
        /// Plain output, for the systemd journal
        #[arg(long, hide = true)]
        quiet: bool,
    },
    /// Declare one in the config with a source (downloaded again on a fresh install), then
    /// drop the loose file. A GitHub repo source follows its releases on `mx update`.
    #[command(visible_alias = "declare")]
    Keep {
        /// An AppImage in ~/AppImages (see mx ap ls), or a new app name
        name: String,
        /// owner/repo or a GitHub URL (follows releases), or a download URL (pinned).
        /// Left out: read from the AppImage's update info, or looked up on GitHub, else asked
        source: Option<String>,
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Delete AppImages and their launcher entries
    #[command(visible_alias = "rm")]
    Remove {
        #[arg(required = true)]
        names: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum SkillCmd {
    /// Link the skill into every agent's skills folder found (~/.agents/skills, plus
    /// ~/.claude, ~/.codex, ~/.gemini, ~/.config/opencode, ~/.copilot when they exist)
    Install,
    /// Remove those links
    Uninstall,
    /// Where the skill is, and where it's linked
    #[command(visible_alias = "ls")]
    Status,
}
