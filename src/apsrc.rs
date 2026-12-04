//! Where a declared AppImage comes from. A GitHub repo is a real source: manax takes the
//! file from its latest release and `mx update` moves to newer releases. A plain URL
//! is pinned. `mx ap keep <app>` without a source works it out from the file itself.
use crate::appimage::Loose;
use crate::files::Spec;
use crate::sys::capture;
use crate::ui::{self, note, step};
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

pub enum Source {
    /// owner/repo, and which release file (`*` = the version part)
    Github {
        repo: String,
        want: Option<String>,
    },
    Url(String),
}

impl Source {
    fn describe(&self) -> String {
        match self {
            Source::Github { repo, .. } => format!("github:{repo} (latest release)"),
            Source::Url(u) => u.clone(),
        }
    }
}

pub struct Release {
    pub tag: String,
    /// (file name, download url), AppImages only
    pub assets: Vec<(String, String)>,
}

fn gh(path: &str) -> Result<serde_json::Value> {
    let out = capture(
        Command::new("curl")
            .args(["-sSfL", "--max-time", "20"])
            .args(["-H", "Accept: application/vnd.github+json"])
            .arg(format!("https://api.github.com/{path}")),
    )?;
    Ok(serde_json::from_str(&out)?)
}

pub fn latest(repo: &str) -> Result<Release> {
    let v = gh(&format!("repos/{repo}/releases/latest"))
        .with_context(|| format!("couldn't read the latest release of github:{repo}"))?;
    let assets = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some((
                a["name"].as_str()?.to_string(),
                a["browser_download_url"].as_str()?.to_string(),
            ))
        })
        .filter(|(n, _)| n.to_lowercase().ends_with(".appimage"))
        .collect();
    Ok(Release {
        tag: v["tag_name"].as_str().unwrap_or("").to_string(),
        assets,
    })
}

/// "v1.2.3" -> "1.2.3"
pub fn bare(tag: &str) -> &str {
    tag.trim_start_matches(['v', 'V'])
}

/// "App-1.2.3-x86_64.AppImage" + "1.2.3" -> "App-*-x86_64.AppImage": the same file in
/// other releases.
fn pattern(file: &str, version: &str) -> String {
    let v = bare(version);
    if v.is_empty() {
        file.to_string()
    } else {
        file.replace(v, "*")
    }
}

/// Glob with `*` only, ignoring case.
fn glob(pat: &str, s: &str) -> bool {
    let (pat, s) = (pat.to_lowercase(), s.to_lowercase());
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == s;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !s.starts_with(first) || !s[first.len()..].ends_with(last) {
        return false;
    }
    let mut pos = first.len();
    let end = s.len() - last.len();
    for p in &parts[1..parts.len() - 1] {
        match s[pos..end].find(p) {
            Some(j) => pos += j + p.len(),
            None => return false,
        }
    }
    pos <= end
}

/// The release file for this machine: the wanted one, else the only x86_64 one, else ask.
fn choose(rel: &Release, want: Option<&str>) -> Result<(String, String)> {
    if let Some(w) = want
        && let Some(a) = rel.assets.iter().find(|(n, _)| glob(w, n))
    {
        return Ok(a.clone());
    }
    let ours: Vec<&(String, String)> = rel
        .assets
        .iter()
        .filter(|(n, _)| {
            let l = n.to_lowercase();
            !["arm64", "aarch64", "armhf", "armv7", "i386", "i686"]
                .iter()
                .any(|a| l.contains(a))
        })
        .collect();
    match ours.len() {
        0 => bail!(
            "its latest release ({}) has no AppImage for this machine",
            rel.tag
        ),
        1 => Ok(ours[0].clone()),
        _ => {
            let rows: Vec<Vec<String>> = ours.iter().map(|(n, _)| vec![n.clone()]).collect();
            let i = ui::pick("which AppImage?", &["file"], &rows, false)?[0];
            Ok(ours[i].clone())
        }
    }
}

/// What the user typed as a source.
pub fn parse(s: &str) -> Result<Source> {
    let s = s.trim().trim_end_matches('/');
    let gh_path = s
        .strip_prefix("github:")
        .or_else(|| s.strip_prefix("https://github.com/"))
        .or_else(|| s.strip_prefix("github.com/"))
        .or_else(|| (!s.contains(':') && s.split('/').count() == 2).then_some(s));
    if let Some(rest) = gh_path {
        let p: Vec<&str> = rest.split('/').collect();
        if p.len() < 2 || p[0].is_empty() || p[1].is_empty() {
            bail!("'{s}' isn't a GitHub repo (owner/repo)");
        }
        let repo = format!("{}/{}", p[0], p[1].trim_end_matches(".git"));
        // a release download link: .../releases/download/<tag>/<file>
        let want = (p.get(2) == Some(&"releases") && p.get(3) == Some(&"download"))
            .then(|| p.get(5).map(|f| pattern(f, p.get(4).unwrap_or(&""))))
            .flatten();
        return Ok(Source::Github { repo, want });
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return Ok(Source::Url(s.to_string()));
    }
    bail!("'{s}' isn't a source: give a GitHub repo (owner/repo) or a download URL")
}

// ---------- finding the source of a downloaded file ----------

fn read_at(f: &mut File, off: u64, len: u64) -> Option<Vec<u8>> {
    if len > 1 << 20 {
        return None;
    }
    let mut b = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(off)).ok()?;
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// The contents of one ELF section (64-bit little-endian, like every x86_64 AppImage).
fn elf_section(file: &Path, want: &str) -> Option<Vec<u8>> {
    let mut f = File::open(file).ok()?;
    let mut h = [0u8; 64];
    f.read_exact(&mut h).ok()?;
    if &h[..4] != b"\x7fELF" || h[4] != 2 {
        return None;
    }
    let u16_at = |o: usize| u16::from_le_bytes([h[o], h[o + 1]]) as usize;
    let shoff = u64::from_le_bytes(h[0x28..0x30].try_into().ok()?);
    let (ent, num, stridx) = (u16_at(0x3a), u16_at(0x3c), u16_at(0x3e));
    if ent < 64 || num == 0 || num > 512 || stridx >= num {
        return None;
    }
    let sh = read_at(&mut f, shoff, (ent * num) as u64)?;
    let u64_at = |i: usize, o: usize| {
        u64::from_le_bytes(sh[i * ent + o..i * ent + o + 8].try_into().unwrap())
    };
    let strtab = read_at(&mut f, u64_at(stridx, 0x18), u64_at(stridx, 0x20))?;
    for i in 0..num {
        let n = u32::from_le_bytes(sh[i * ent..i * ent + 4].try_into().unwrap()) as usize;
        let name = strtab.get(n..)?.split(|&b| b == 0).next()?;
        if name == want.as_bytes() {
            return read_at(&mut f, u64_at(i, 0x18), u64_at(i, 0x20));
        }
    }
    None
}

/// The update info AppImage tools embed (`.upd_info`), when the app ships one.
fn update_info(file: &Path) -> Option<Source> {
    let raw = elf_section(file, ".upd_info")?;
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_matches(char::from(0)).trim();
    let p: Vec<&str> = text.split('|').collect();
    match p.first().copied()? {
        "gh-releases-zsync" if p.len() >= 5 => Some(Source::Github {
            repo: format!("{}/{}", p[1], p[2]),
            want: Some(p[4].trim_end_matches(".zsync").to_string()),
        }),
        "zsync" if p.len() >= 2 => Some(Source::Url(p[1].trim_end_matches(".zsync").to_string())),
        _ => None,
    }
}

/// Look the app up on GitHub: a repo whose latest release has this very file.
fn search_github(l: &Loose, file_name: &str, want: &str) -> Option<Source> {
    let mut queries = vec![
        crate::appimage::plain_title(&l.title),
        l.name.replace('-', " "),
    ];
    queries.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let mut seen: Vec<String> = vec![];
    for q in queries {
        let q = q.trim().replace(' ', "+");
        let Ok(v) = gh(&format!("search/repositories?q={q}&per_page=4")) else {
            continue;
        };
        for item in v["items"].as_array().into_iter().flatten() {
            let Some(repo) = item["full_name"].as_str() else {
                continue;
            };
            if seen.iter().any(|s| s == repo) || seen.len() >= 6 {
                continue;
            }
            seen.push(repo.to_string());
            if let Ok(rel) = latest(repo)
                && rel
                    .assets
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(file_name) || glob(want, n))
            {
                return Some(Source::Github {
                    repo: repo.to_string(),
                    want: Some(want.to_string()),
                });
            }
        }
    }
    None
}

fn discover(l: &Loose, file_name: &str, want: &str) -> Option<(Source, &'static str)> {
    if let Some(s) = update_info(&l.file) {
        return Some((s, "from the update info inside the AppImage"));
    }
    step(&format!("looking for {} on GitHub", l.title));
    search_github(l, file_name, want).map(|s| (s, "its latest release has this same file"))
}

/// The catalog entry for an AppImage: from `source`, or found from the loose file.
pub fn spec_for(app: &str, loose: Option<&Loose>, source: Option<&str>) -> Result<Spec> {
    let file_name = loose
        .and_then(|l| l.file.file_name())
        .map(|f| f.to_string_lossy().into_owned());
    let local_want = file_name
        .as_deref()
        .map(|f| pattern(f, loose.map(|l| l.version.as_str()).unwrap_or("")));

    let src = match source {
        Some(s) => parse(s)?,
        None => {
            let found = match (loose, &file_name, &local_want) {
                (Some(l), Some(f), Some(w)) => discover(l, f, w),
                _ => None,
            };
            match found {
                // no terminal: a found source is used as is (it matched this exact file)
                Some((s, how)) if !ui::interactive() => {
                    note(&format!("source: {} ({how})", s.describe()));
                    s
                }
                Some((s, how))
                    if ui::confirm(&format!("found {} ({how}). Use it?", s.describe()), true) =>
                {
                    s
                }
                _ => ask(app)?,
            }
        }
    };

    match src {
        Source::Github { repo, want } => {
            let rel = latest(&repo)?;
            let (asset, url) = choose(&rel, want.as_deref().or(local_want.as_deref()))?;
            let mut spec = crate::flake::appimage_spec(&url, bare(&rel.tag))?;
            spec.asset = Some(pattern(&asset, &rel.tag));
            spec.repo = Some(repo);
            Ok(spec)
        }
        Source::Url(url) => {
            note(
                "a plain URL is pinned: `mx update` can't look for newer versions (a GitHub repo can)",
            );
            let version = loose.map(|l| l.version.as_str()).unwrap_or("");
            crate::flake::appimage_spec(&url, version)
        }
    }
}

fn ask(app: &str) -> Result<Source> {
    if !ui::interactive() {
        bail!(
            "couldn't find where {app} comes from. Say it: mx ap keep {app} <owner/repo or download URL>"
        );
    }
    let line = ui::ask_line(&format!(
        "where does {app} come from? GitHub repo (owner/repo) or download URL"
    ))?;
    parse(&line)
}

/// A newer release for a declared AppImage with a GitHub source, as a new entry.
pub fn refresh(spec: &Spec) -> Result<Option<Spec>> {
    let Some(repo) = &spec.repo else {
        return Ok(None);
    };
    let rel = latest(repo)?;
    if spec.version.as_deref() == Some(bare(&rel.tag)) {
        return Ok(None);
    }
    let (asset, url) = choose(&rel, spec.asset.as_deref())?;
    let mut new = crate::flake::appimage_spec(&url, bare(&rel.tag))?;
    new.repo = spec.repo.clone();
    new.asset = Some(pattern(&asset, &rel.tag));
    new.system = spec.system;
    Ok(Some(new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("App-*-x86_64.AppImage", "app-2.0-x86_64.appimage"));
        assert!(!glob("App-*-x86_64.AppImage", "App-2.0-arm64.AppImage"));
        assert!(glob("T3-Code-x86_64.AppImage", "T3-Code-x86_64.AppImage"));
        assert_eq!(
            pattern("App-1.2-x86_64.AppImage", "v1.2"),
            "App-*-x86_64.AppImage"
        );
    }

    #[test]
    fn sources() {
        assert!(matches!(
            parse("pingdotgg/t3code").unwrap(),
            Source::Github { .. }
        ));
        match parse("https://github.com/o/r/releases/download/v1.0/App-1.0.AppImage").unwrap() {
            Source::Github { repo, want } => {
                assert_eq!(repo, "o/r");
                assert_eq!(want.as_deref(), Some("App-*.AppImage"));
            }
            _ => panic!(),
        }
        assert!(matches!(
            parse("https://example.com/a.AppImage").unwrap(),
            Source::Url(_)
        ));
        assert!(parse("nonsense").is_err());
    }
}
