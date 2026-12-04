//! Where things are: the nixos-config repo, this host, and manax's files inside it.
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

pub struct Ctx {
    pub repo: PathBuf,
    pub host: String,
    pub no_apply: bool,
}

impl Ctx {
    pub fn new(repo: Option<PathBuf>, host: Option<String>, no_apply: bool) -> Result<Self> {
        let repo = match repo {
            Some(r) => r,
            None => config_repo().unwrap_or_else(|| home().join("nixos-config")),
        };
        let repo = expand(&repo);
        if !repo.join("flake.nix").exists() {
            bail!(
                "{} has no flake.nix. Point manax at your nixos-config with --repo, MANAX_REPO, \
                 or `repo = \"...\"` in ~/.config/manax/config.toml",
                repo.display()
            );
        }
        let repo = repo.canonicalize().context("resolving repo path")?;
        let host = match host {
            Some(h) => h,
            None => std::fs::read_to_string("/proc/sys/kernel/hostname")
                .context("reading hostname")?
                .trim()
                .to_string(),
        };
        if !repo.join("hosts").join(&host).is_dir() {
            bail!(
                "no hosts/{host} in {}. Use --host or MANAX_HOST.",
                repo.display()
            );
        }
        Ok(Ctx {
            repo,
            host,
            no_apply,
        })
    }

    pub fn catalog_path(&self) -> PathBuf {
        self.repo.join("packages/catalog.toml")
    }
    pub fn host_path(&self) -> PathBuf {
        self.repo
            .join("hosts")
            .join(&self.host)
            .join("packages.toml")
    }
    pub fn custom_path(&self, app: &str) -> PathBuf {
        self.repo.join("packages/custom").join(format!("{app}.nix"))
    }
    pub fn flake_attr(&self) -> String {
        format!("{}#nixosConfigurations.{}", self.repo.display(), self.host)
    }
    /// Path relative to the repo, for git and messages.
    pub fn rel<'a>(&self, p: &'a Path) -> &'a Path {
        p.strip_prefix(&self.repo).unwrap_or(p)
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn expand(p: &Path) -> PathBuf {
    match p.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => p.to_path_buf(),
    }
}

/// `repo = "..."` from ~/.config/manax/config.toml
fn config_repo() -> Option<PathBuf> {
    let dir = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join(".config"));
    let text = std::fs::read_to_string(dir.join("manax/config.toml")).ok()?;
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    doc.get("repo")?.as_str().map(PathBuf::from)
}
