//! packages/catalog.toml and hosts/<host>/packages.toml, edited with toml_edit so
//! comments and layout you wrote by hand survive every change.
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Table, value};

/// A TOML file plus what it looked like when loaded, so a failed rebuild can put it back.
pub struct TomlFile {
    pub path: PathBuf,
    pub doc: DocumentMut,
    original: Option<String>,
    template: &'static str,
}

impl TomlFile {
    fn load(path: PathBuf, template: &'static str) -> Result<Self> {
        let original = std::fs::read_to_string(&path).ok();
        let text = original.clone().unwrap_or_else(|| template.to_string());
        let doc = text
            .parse::<DocumentMut>()
            .with_context(|| format!("parsing {}", path.display()))?;
        Ok(TomlFile {
            path,
            doc,
            original,
            template,
        })
    }

    /// The file as it was when loaded.
    pub fn before(&self) -> TomlFile {
        let text = self
            .original
            .clone()
            .unwrap_or_else(|| self.template.to_string());
        TomlFile {
            path: self.path.clone(),
            doc: text.parse().unwrap_or_default(),
            original: self.original.clone(),
            template: self.template,
        }
    }

    pub fn changed(&self) -> bool {
        self.original.as_deref() != Some(&self.doc.to_string())
    }

    pub fn save(&self) -> Result<bool> {
        if !self.changed() {
            return Ok(false);
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, self.doc.to_string())
            .with_context(|| format!("writing {}", self.path.display()))?;
        Ok(true)
    }

    /// Put the file back as it was when loaded (deleting it if it didn't exist).
    pub fn restore(&self) -> Result<()> {
        match &self.original {
            Some(text) => std::fs::write(&self.path, text)?,
            None => {
                let _ = std::fs::remove_file(&self.path);
            }
        }
        Ok(())
    }
}

// ---------- string arrays ----------

pub fn str_array(item: Option<&Item>) -> Vec<String> {
    item.and_then(|i| i.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn array_mut<'a>(t: &'a mut Table, key: &str) -> &'a mut Array {
    if !t.get(key).is_some_and(|i| i.is_array()) {
        t.insert(key, value(Array::new()));
    }
    t.get_mut(key).unwrap().as_array_mut().unwrap()
}

/// Add `s` if missing. Keeps the array one-per-line if it already is, and switches
/// long arrays to one-per-line so diffs stay readable.
fn push_unique(t: &mut Table, key: &str, s: &str) -> bool {
    let arr = array_mut(t, key);
    if arr.iter().any(|v| v.as_str() == Some(s)) {
        return false;
    }
    arr.push(s);
    let multiline = arr.trailing().as_str().is_some_and(|x| x.contains('\n'))
        || arr.iter().any(|v| {
            v.decor()
                .prefix()
                .and_then(|p| p.as_str())
                .is_some_and(|p| p.contains('\n'))
        });
    if multiline || arr.len() > 6 {
        for v in arr.iter_mut() {
            v.decor_mut().set_prefix("\n  ");
            v.decor_mut().set_suffix("");
        }
        arr.set_trailing("\n");
        arr.set_trailing_comma(true);
    }
    true
}

fn remove_value(t: &mut Table, key: &str, s: &str) -> bool {
    let Some(arr) = t.get_mut(key).and_then(|i| i.as_array_mut()) else {
        return false;
    };
    let before = arr.len();
    arr.retain(|v| v.as_str() != Some(s));
    // On one-line arrays, keep `["a", "b"]` spacing when the first item goes away.
    if let Some(first) = arr.get_mut(0)
        && first
            .decor()
            .prefix()
            .and_then(|p| p.as_str())
            .is_some_and(|p| !p.contains('\n'))
    {
        first.decor_mut().set_prefix("");
    }
    before != arr.len()
}

// ---------- catalog ----------

const CATALOG_TEMPLATE: &str = "\
# manax catalog: every app you know about, grouped in profiles (one profile per app).
# Which of them are installed is decided per machine in hosts/<host>/packages.toml.
# Edit by hand or with `mx`; comments and layout are kept.
#
# Apps are nixpkgs attributes unless [apps.<name>] says otherwise:
#   source = \"nixpkgs\"   attr = \"wineWow64Packages.staging\"
#   source = \"flake\"     input = \"helium\"  package = \"default\"
#   source = \"flatpak\"   id = \"org.vinegarhq.Sober\"
#   source = \"appimage\"  url = \"...\"  hash = \"sha256-...\"  version = \"1.0\"
#                        repo = \"owner/repo\"  asset = \"App-*-x86_64.AppImage\"  (mx update follows releases)
#   source = \"nixos\"     enable = [\"programs.steam.enable\"]  match = [\"steam\"]
#                        input = \"dms\"  module = \"default\"  (imports inputs.dms.nixosModules.default)
#                        [apps.<name>.settings] \"programs.foo.bar\" = true  (any option, any value)
#   source = \"custom\"    builds packages/custom/<name>.nix
";

/// How an app gets installed: [apps.<name>] in the catalog (default: nixpkgs attr = name).
#[derive(Default, Clone, Debug)]
pub struct Spec {
    pub source: String,
    pub attr: Option<String>,
    pub input: Option<String>,
    pub package: Option<String>,
    pub id: Option<String>,
    pub url: Option<String>,
    pub hash: Option<String>,
    pub version: Option<String>,
    /// appimage: GitHub repo (owner/repo) whose releases `mx update` follows
    pub repo: Option<String>,
    /// appimage: release file name, `*` for the version
    pub asset: Option<String>,
    pub enable: Vec<String>,
    /// nixos: a module to import, from the flake input `input` (its nixosModules.<module>)
    pub module: Option<String>,
    /// nixos: option path -> value, set while the app is installed
    pub settings: Vec<(String, toml_edit::Value)>,
    pub matches: Vec<String>,
    /// install system-wide instead of in the app profile
    pub system: bool,
}

impl Spec {
    /// Needs a system rebuild (NixOS options, flatpaks, `system = true`), vs. the app profile.
    pub fn is_system(&self) -> bool {
        self.system || matches!(self.source.as_str(), "nixos" | "flatpak")
    }

    pub fn nixpkgs() -> Self {
        Spec {
            source: "nixpkgs".into(),
            ..Default::default()
        }
    }

    /// One-line description of where the app comes from.
    pub fn origin(&self, app: &str) -> String {
        match self.source.as_str() {
            "nixpkgs" => self.attr.clone().unwrap_or_else(|| app.to_string()),
            "flake" => format!(
                "{}#{}",
                self.input.as_deref().unwrap_or(app),
                self.package.as_deref().unwrap_or("default")
            ),
            "flatpak" => self.id.clone().unwrap_or_default(),
            "appimage" => match &self.repo {
                Some(r) => format!("github:{r} · {}", self.asset.as_deref().unwrap_or("")),
                None => self.url.clone().unwrap_or_default(),
            },
            "nixos" => match &self.module {
                Some(m) => {
                    let from = format!("{}#nixosModules.{m}", self.input.as_deref().unwrap_or(app));
                    if self.enable.is_empty() {
                        from
                    } else {
                        format!("{from} · {}", self.enable.join(", "))
                    }
                }
                None => self.enable.join(", "),
            },
            "custom" => format!("packages/custom/{app}.nix"),
            _ => String::new(),
        }
    }

    fn to_table(&self) -> Table {
        let mut t = Table::new();
        t.insert("source", value(&self.source));
        for (k, v) in [
            ("attr", &self.attr),
            ("input", &self.input),
            ("package", &self.package),
            ("module", &self.module),
            ("id", &self.id),
            ("url", &self.url),
            ("hash", &self.hash),
            ("version", &self.version),
            ("repo", &self.repo),
            ("asset", &self.asset),
        ] {
            if let Some(v) = v {
                t.insert(k, value(v));
            }
        }
        if self.system {
            t.insert("system", value(true));
        }
        for (k, list) in [("enable", &self.enable), ("match", &self.matches)] {
            if !list.is_empty() {
                t.insert(k, value(list.iter().map(String::as_str).collect::<Array>()));
            }
        }
        if !self.settings.is_empty() {
            let mut st = Table::new();
            for (k, v) in &self.settings {
                st.insert(k, Item::Value(v.clone()));
            }
            t.insert("settings", Item::Table(st));
        }
        t
    }
}

pub struct Catalog(pub TomlFile);

impl Catalog {
    pub fn load(path: PathBuf) -> Result<Self> {
        Ok(Catalog(TomlFile::load(path, CATALOG_TEMPLATE)?))
    }

    pub fn before(&self) -> Catalog {
        Catalog(self.0.before())
    }

    fn section(&self, name: &str) -> Option<&Table> {
        self.0.doc.get(name).and_then(|i| i.as_table())
    }

    fn section_mut(&mut self, name: &str) -> &mut Table {
        let doc = self.0.doc.as_table_mut();
        if !doc.get(name).is_some_and(|i| i.is_table()) {
            let mut t = Table::new();
            t.set_implicit(true);
            doc.insert(name, Item::Table(t));
        }
        doc.get_mut(name).unwrap().as_table_mut().unwrap()
    }

    pub fn profiles(&self) -> Vec<String> {
        self.section("profiles")
            .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
            .unwrap_or_default()
    }

    pub fn has_profile(&self, p: &str) -> bool {
        self.section("profiles").is_some_and(|t| t.contains_key(p))
    }

    pub fn description(&self, p: &str) -> Option<String> {
        self.section("profiles")?
            .get(p)?
            .get("description")?
            .as_str()
            .map(String::from)
    }

    pub fn profile_apps(&self, p: &str) -> Vec<String> {
        str_array(
            self.section("profiles")
                .and_then(|t| t.get(p))
                .and_then(|t| t.get("apps")),
        )
    }

    pub fn profile_of(&self, app: &str) -> Option<String> {
        self.profiles()
            .into_iter()
            .find(|p| self.profile_apps(p).iter().any(|a| a == app))
    }

    /// Apps with an [apps.<name>] entry but in no profile.
    pub fn unprofiled(&self) -> Vec<String> {
        let Some(apps) = self.section("apps") else {
            return vec![];
        };
        apps.iter()
            .map(|(k, _)| k.to_string())
            .filter(|a| self.profile_of(a).is_none())
            .collect()
    }

    pub fn all_apps(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .profiles()
            .iter()
            .flat_map(|p| self.profile_apps(p))
            .collect();
        all.extend(self.unprofiled());
        all
    }

    pub fn has_app(&self, app: &str) -> bool {
        self.profile_of(app).is_some() || self.section("apps").is_some_and(|t| t.contains_key(app))
    }

    pub fn spec(&self, app: &str) -> Spec {
        let Some(t) = self.section("apps").and_then(|t| t.get(app)) else {
            return Spec::nixpkgs();
        };
        let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(String::from);
        Spec {
            source: s("source").unwrap_or_else(|| "nixpkgs".into()),
            attr: s("attr"),
            input: s("input"),
            package: s("package"),
            id: s("id"),
            url: s("url"),
            hash: s("hash"),
            version: s("version"),
            repo: s("repo"),
            asset: s("asset"),
            enable: str_array(t.get("enable")),
            module: s("module"),
            settings: t
                .get("settings")
                .and_then(|v| v.as_table_like())
                .map(|st| {
                    st.iter()
                        .filter_map(|(k, v)| Some((k.to_string(), v.as_value()?.clone())))
                        .collect()
                })
                .unwrap_or_default(),
            matches: str_array(t.get("match")),
            system: t.get("system").and_then(|v| v.as_bool()).unwrap_or(false),
        }
    }

    pub fn set_spec(&mut self, app: &str, spec: &Spec) {
        let t = self.section_mut("apps");
        t.insert(app, Item::Table(spec.to_table()));
    }

    /// Make sure an app without a profile still has an [apps.<name>] entry (that's what
    /// keeps it in the catalog).
    fn keep_in_catalog(&mut self, app: &str) {
        if !self.section("apps").is_some_and(|t| t.contains_key(app)) {
            let spec = self.spec(app);
            self.set_spec(app, &spec);
        }
    }

    pub fn add_profile(&mut self, name: &str, description: Option<&str>) -> Result<()> {
        if self.has_profile(name) {
            bail!("profile '{name}' already exists");
        }
        if name == "none" || name.is_empty() {
            bail!("'{name}' can't be a profile name");
        }
        let mut t = Table::new();
        if let Some(d) = description {
            t.insert("description", value(d));
        }
        t.insert("apps", value(Array::new()));
        self.section_mut("profiles").insert(name, Item::Table(t));
        Ok(())
    }

    /// Delete a profile; returns its apps, which stay in the catalog without a profile.
    pub fn remove_profile(&mut self, name: &str) -> Result<Vec<String>> {
        if !self.has_profile(name) {
            bail!("no profile '{name}'");
        }
        let apps = self.profile_apps(name);
        self.section_mut("profiles").remove(name);
        for a in &apps {
            self.keep_in_catalog(a);
        }
        Ok(apps)
    }

    /// Put `app` in `profile` (None = no profile), taking it out of any other.
    pub fn set_profile(&mut self, app: &str, profile: Option<&str>) -> Result<()> {
        if let Some(p) = profile
            && !self.has_profile(p)
        {
            bail!("no profile '{p}' (create it with: mx profile add {p})");
        }
        for p in self.profiles() {
            let t = self
                .section_mut("profiles")
                .get_mut(&p)
                .and_then(|i| i.as_table_mut())
                .unwrap();
            remove_value(t, "apps", app);
        }
        match profile {
            Some(p) => {
                let t = self
                    .section_mut("profiles")
                    .get_mut(p)
                    .and_then(|i| i.as_table_mut())
                    .unwrap();
                push_unique(t, "apps", app);
            }
            None => self.keep_in_catalog(app),
        }
        Ok(())
    }

    pub fn forget(&mut self, app: &str) {
        for p in self.profiles() {
            let t = self
                .section_mut("profiles")
                .get_mut(&p)
                .and_then(|i| i.as_table_mut())
                .unwrap();
            remove_value(t, "apps", app);
        }
        self.section_mut("apps").remove(app);
    }
}

// ---------- host ----------

const HOST_TEMPLATE: &str = "\
# What this machine installs from packages/catalog.toml. Managed by manax (`mx`).
#   profiles  profiles that are on: all their apps get installed...
#   removed   ...except these
#   extra     apps installed on their own (no profile, or their profile is off)
#   ignore    hidden from the no-profile list in `mx list`
profiles = []
removed = []
extra = []
ignore = []
";

pub struct HostCfg(pub TomlFile);

impl HostCfg {
    pub fn load(path: PathBuf) -> Result<Self> {
        Ok(HostCfg(TomlFile::load(path, HOST_TEMPLATE)?))
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        str_array(self.0.doc.get(key))
    }
    pub fn has(&self, key: &str, s: &str) -> bool {
        self.list(key).iter().any(|x| x == s)
    }
    pub fn add(&mut self, key: &str, s: &str) -> bool {
        push_unique(self.0.doc.as_table_mut(), key, s)
    }
    pub fn remove(&mut self, key: &str, s: &str) -> bool {
        remove_value(self.0.doc.as_table_mut(), key, s)
    }

    /// Everything about the config that the *system* depends on: installed apps that
    /// need NixOS, with their full spec. If this is unchanged, only the app profile
    /// needs rebuilding.
    pub fn system_key(&self, cat: &Catalog) -> std::collections::BTreeSet<String> {
        cat.all_apps()
            .into_iter()
            .chain(self.list("extra"))
            .filter(|a| self.wants(cat, a))
            .filter_map(|a| {
                let s = cat.spec(&a);
                s.is_system().then(|| format!("{a} {s:?}"))
            })
            .collect()
    }

    pub fn before(&self) -> HostCfg {
        HostCfg(self.0.before())
    }

    pub fn profile_on(&self, p: &str) -> bool {
        self.has("profiles", p)
    }

    /// Is `app` meant to be installed, according to the config?
    pub fn wants(&self, cat: &Catalog, app: &str) -> bool {
        if self.has("extra", app) {
            return true;
        }
        match cat.profile_of(app) {
            Some(p) => self.profile_on(&p) && !self.has("removed", app),
            None => false,
        }
    }

    /// Change the config so `app` is (or isn't) installed, with the smallest edit.
    pub fn set_wanted(&mut self, cat: &Catalog, app: &str, want: bool) {
        let via_profile = cat.profile_of(app).is_some_and(|p| self.profile_on(&p));
        if want {
            self.remove("removed", app);
            if !via_profile {
                self.add("extra", app);
            }
        } else {
            self.remove("extra", app);
            if via_profile {
                self.add("removed", app);
            }
        }
    }

    /// Drop every mention of `app`.
    pub fn forget(&mut self, app: &str) {
        self.remove("extra", app);
        self.remove("removed", app);
    }
}

impl Spec {
    /// The flake input this app needs, if any: a flake package, or a NixOS module.
    pub fn flake_input(&self, app: &str) -> Option<String> {
        let uses = self.source == "flake" || (self.source == "nixos" && self.module.is_some());
        uses.then(|| self.input.clone().unwrap_or_else(|| app.to_string()))
    }

    /// Where settings without a full path go: `programs.foo.` for `programs.foo.enable`.
    pub fn namespace(&self) -> Option<String> {
        self.enable
            .first()
            .and_then(|e| e.strip_suffix(".enable"))
            .map(|ns| format!("{ns}."))
    }

    pub fn set_setting(&mut self, option: &str, v: Option<toml_edit::Value>) {
        self.settings.retain(|(k, _)| k != option);
        if let Some(v) = v {
            self.settings.push((option.to_string(), v));
            self.settings.sort_by(|a, b| a.0.cmp(&b.0));
        }
    }
}
