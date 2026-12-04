//! Loose AppImages: ~/AppImages is the source of truth. `mx ap sync` (run by a systemd
//! path unit whenever ~/Downloads or ~/AppImages changes) moves finished *.AppImage
//! downloads there and gives every AppImage a launcher entry + icon, so app launchers
//! (dux, fuzzel, rofi, GNOME, ...) find it. Deleting the file removes the entry.
use crate::ctx::home;
use crate::sys::{capture, human_size};
use crate::ui::{self, dim, step};
use anyhow::{Context, Result, bail};
use comfy_table::{Attribute, Cell};
use std::path::{Path, PathBuf};
use std::process::Command;

const PREFIX: &str = "manax-ap-";
const MARK: &str = "X-Manax-AppImage";

pub fn dir() -> PathBuf {
    home().join("AppImages")
}
fn apps_dir() -> PathBuf {
    home().join(".local/share/applications")
}
fn icons_dir() -> PathBuf {
    home().join(".local/share/icons/hicolor")
}

/// One AppImage in ~/AppImages.
pub struct Loose {
    /// short name used by mx: "t3-code"
    pub name: String,
    /// Name= from its desktop entry: "T3 Code"
    pub title: String,
    pub version: String,
    pub file: PathBuf,
    /// our launcher entry, if it has one yet
    pub entry: Option<PathBuf>,
    /// commands in ~/.local/bin that run it (e.g. T3 Code's `t3`): they belong to the app
    pub helpers: Vec<PathBuf>,
}

fn is_appimage(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

/// "T3 Code" -> "t3-code"
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// "T3-Code-1.2.0-x86_64.AppImage" -> "t3-code": drop version and architecture parts.
fn name_from_file(p: &Path) -> String {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut keep = vec![];
    for part in stem.split(['-', '_', '.', ' ']) {
        let l = part.to_lowercase();
        let versionish = l.starts_with(|c: char| c.is_ascii_digit())
            || (l.starts_with('v') && l[1..].starts_with(|c: char| c.is_ascii_digit()));
        let arch = [
            "x86", "x64", "amd64", "aarch64", "arm64", "linux", "appimage", "64",
        ]
        .contains(&l.as_str());
        if versionish || arch {
            break;
        }
        keep.push(l);
    }
    if keep.is_empty() {
        slug(&stem)
    } else {
        slug(&keep.join("-"))
    }
}

/// Key=value pairs of a desktop entry's [Desktop Entry] section.
fn desktop_get(text: &str, key: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// Everything in ~/AppImages, with the launcher entries we made for them.
pub fn list() -> Vec<Loose> {
    let entries: Vec<(PathBuf, String)> = std::fs::read_dir(apps_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(PREFIX))
        .filter_map(|e| Some((e.path(), std::fs::read_to_string(e.path()).ok()?)))
        .collect();
    let mut out = vec![];
    let Ok(files) = std::fs::read_dir(dir()) else {
        return out;
    };
    for f in files.flatten() {
        let file = f.path();
        if !is_appimage(&file) {
            continue;
        }
        let entry = entries
            .iter()
            .find(|(_, t)| desktop_get(t, MARK).is_some_and(|p| Path::new(&p) == file));
        let text = entry.map(|(_, t)| t.as_str()).unwrap_or("");
        let title = desktop_get(text, "Name").unwrap_or_else(|| name_from_file(&file));
        out.push(Loose {
            name: entry
                .and_then(|(p, _)| {
                    p.file_stem()?
                        .to_string_lossy()
                        .strip_prefix(PREFIX)
                        .map(String::from)
                })
                .unwrap_or_else(|| name_from_file(&file)),
            title,
            version: desktop_get(text, "X-AppImage-Version").unwrap_or_default(),
            entry: entry.map(|(p, _)| p.clone()),
            helpers: helpers_of(&file),
            file,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn find(name: &str) -> Option<Loose> {
    let n = name.to_lowercase();
    list().into_iter().find(|l| {
        l.name == n
            || slug(&plain_title(&l.title)) == slug(&n)
            || l.file
                .file_name()
                .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

/// A download that's done: a real ELF file, and the browser's temp file is gone.
fn finished(p: &Path) -> bool {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = p.parent().unwrap_or(Path::new("."));
    let partial = [".part", ".crdownload", ".download"]
        .iter()
        .any(|s| parent.join(format!("{name}{s}")).exists());
    let elf = std::fs::File::open(p).ok().is_some_and(|mut f| {
        let mut m = [0u8; 4];
        std::io::Read::read_exact(&mut f, &mut m).is_ok() && &m == b"\x7fELF"
    });
    !partial && elf
}

/// Where the squashfs image starts: right after the ELF runtime (end of its section headers).
fn squashfs_offset(file: &Path) -> Result<u64> {
    use std::io::Read;
    let mut head = [0u8; 64];
    std::fs::File::open(file)?.read_exact(&mut head)?;
    if &head[..4] != b"\x7fELF" || head[4] != 2 {
        bail!("not a 64-bit ELF AppImage");
    }
    let shoff = u64::from_le_bytes(head[0x28..0x30].try_into()?);
    let shentsize = u16::from_le_bytes(head[0x3a..0x3c].try_into()?) as u64;
    let shnum = u16::from_le_bytes(head[0x3c..0x3e].try_into()?) as u64;
    Ok(shoff + shentsize * shnum)
}

/// Make (or refresh) the launcher entry and icon for one AppImage. Returns its short name.
fn integrate(file: &Path) -> Result<String> {
    let offset = squashfs_offset(file)?;
    let tmp = std::env::temp_dir().join(format!("manax-ap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let extract = |paths: &[String]| -> Result<()> {
        capture(
            Command::new("unsquashfs")
                .args(["-q", "-n", "-f", "-o", &offset.to_string(), "-d"])
                .arg(&tmp)
                .arg(file)
                .args(paths),
        )
        .context("reading the AppImage (unsquashfs)")?;
        Ok(())
    };
    // root-level desktop file and icons only (wildcards stay within the top directory)
    extract(&["*.desktop", ".DirIcon", "*.png", "*.svg"].map(String::from))?;
    // icons are often links into usr/share/icons/...: pull in what they point to
    for _ in 0..3 {
        let targets: Vec<String> = std::fs::read_dir(&tmp)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_symlink() && !p.exists())
            .filter_map(|p| std::fs::read_link(&p).ok())
            .filter(|t| t.is_relative())
            .map(|t| t.display().to_string())
            .collect();
        if targets.is_empty() {
            break;
        }
        extract(&targets)?;
    }
    let result = write_entry(file, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// "T3 Code (Beta)" -> "T3 Code"
pub fn plain_title(t: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn write_entry(file: &Path, root: &Path) -> Result<String> {
    let desktop = std::fs::read_dir(root)?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "desktop"));
    let original = desktop
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let title = desktop_get(&original, "Name").unwrap_or_else(|| name_from_file(file));
    let name = slug(&plain_title(&title));
    let id = format!("{PREFIX}{name}");

    // Icon: .DirIcon (often a link to the real one), else the file Icon= names
    let icon_key = desktop_get(&original, "Icon").unwrap_or_default();
    let candidates = [
        root.join(".DirIcon"),
        root.join(format!("{icon_key}.png")),
        root.join(format!("{icon_key}.svg")),
    ];
    let mut icon_name = icon_key.clone();
    for c in candidates {
        let Ok(real) = std::fs::canonicalize(&c) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&real) else {
            continue;
        };
        let ext = if bytes.starts_with(b"\x89PNG") {
            "png"
        } else if String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).contains("<svg") {
            "svg"
        } else {
            continue;
        };
        // PNGs go under their real size (width from the IHDR chunk)
        let px = (ext == "png" && bytes.len() > 24)
            .then(|| u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]))
            .filter(|n| [16, 22, 24, 32, 48, 64, 96, 128, 256, 512].contains(n))
            .unwrap_or(256);
        let sub = if ext == "svg" {
            "scalable/apps".to_string()
        } else {
            format!("{px}x{px}/apps")
        };
        let dest = icons_dir().join(sub).join(format!("{id}.{ext}"));
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::write(&dest, bytes)?;
        icon_name = id.clone();
        break;
    }

    // Desktop entry: the AppImage's own, pointed at the file in ~/AppImages
    let quoted = format!("\"{}\"", file.display());
    let mut out = String::new();
    let mut in_section = false;
    let mut wrote_mark = false;
    let body = if original.trim().is_empty() {
        format!("[Desktop Entry]\nType=Application\nName={title}\nExec=x\nTerminal=false\n")
    } else {
        original.clone()
    };
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_section && !wrote_mark {
                out.push_str(&format!("{MARK}={}\n", file.display()));
                wrote_mark = true;
            }
            in_section = t == "[Desktop Entry]";
            out.push_str(line);
            out.push('\n');
            continue;
        }
        match t.split_once('=') {
            Some(("Exec", v)) => {
                let args = v
                    .split_once(' ')
                    .map(|(_, a)| format!(" {a}"))
                    .unwrap_or_default();
                out.push_str(&format!("Exec={quoted}{args}\n"));
            }
            Some(("TryExec", _)) => {}
            Some((k, _)) if k == MARK => {}
            Some(("Icon", _)) => out.push_str(&format!("Icon={icon_name}\n")),
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if !wrote_mark {
        out.push_str(&format!("{MARK}={}\n", file.display()));
    }
    std::fs::create_dir_all(apps_dir())?;
    std::fs::write(apps_dir().join(format!("{id}.desktop")), out)?;
    Ok(name)
}

fn drop_entry(entry: &Path) {
    let _ = std::fs::remove_file(entry);
    // the icon, in whichever size directory it went
    if let Some(stem) = entry.file_stem() {
        for size in std::fs::read_dir(icons_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            for ext in ["png", "svg"] {
                let _ = std::fs::remove_file(
                    size.path()
                        .join("apps")
                        .join(format!("{}.{ext}", stem.to_string_lossy())),
                );
            }
        }
    }
}

fn make_executable(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perm = std::fs::metadata(p)?.permissions();
    if perm.mode() & 0o111 != 0o111 {
        perm.set_mode(perm.mode() | 0o755);
        std::fs::set_permissions(p, perm)?;
    }
    Ok(())
}

/// Move finished downloads in, give every AppImage an entry, drop entries whose file is gone.
pub fn sync(quiet: bool) -> Result<()> {
    let say = |m: &str| {
        if quiet {
            println!("{m}"); // to the journal
        } else {
            step(m);
        }
    };
    std::fs::create_dir_all(dir())?;

    // 1. ~/Downloads/*.AppImage -> ~/AppImages
    if let Ok(entries) = std::fs::read_dir(home().join("Downloads")) {
        for e in entries.flatten() {
            let p = e.path();
            if !is_appimage(&p) || !finished(&p) {
                continue;
            }
            let dest = dir().join(e.file_name());
            if std::fs::rename(&p, &dest).is_err() {
                std::fs::copy(&p, &dest)?;
                std::fs::remove_file(&p)?;
            }
            say(&format!(
                "moved {} to ~/AppImages",
                e.file_name().to_string_lossy()
            ));
        }
    }

    // 2. entries for AppImages that don't have one
    let mut made: Vec<(String, PathBuf)> = vec![];
    for l in list() {
        // helper commands that still point at the download (moved now or earlier)
        let was = home()
            .join("Downloads")
            .join(l.file.file_name().unwrap_or_default());
        for h in fix_helpers(&was, &l.file) {
            say(&format!("pointed {} at ~/AppImages", h.display()));
        }
        if l.entry.is_some() {
            made.push((l.name.clone(), l.file.clone()));
            continue;
        }
        if !finished(&l.file) {
            continue;
        }
        make_executable(&l.file)?;
        match integrate(&l.file) {
            Ok(name) => {
                say(&format!("added {name} to the app launcher"));
                made.push((name, l.file.clone()));
            }
            Err(e) => say(&format!("skipped {}: {e:#}", l.file.display())),
        }
    }

    // 3. a newer download of the same app replaces the older file
    made.sort();
    for pair in made.windows(2) {
        let ((a, fa), (b, fb)) = (&pair[0], &pair[1]);
        if a == b && fa != fb {
            let age = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
            let (old, new) = if age(fa) < age(fb) {
                (fa, fb)
            } else {
                (fb, fa)
            };
            std::fs::remove_file(old)?;
            integrate(new)?;
            say(&format!(
                "updated {a}: removed the older {}",
                old.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }

    // 4. entries whose AppImage was deleted
    let files: Vec<PathBuf> = list().into_iter().map(|l| l.file).collect();
    for e in std::fs::read_dir(apps_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        if !e.file_name().to_string_lossy().starts_with(PREFIX) {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        if let Some(target) = desktop_get(&text, MARK)
            && !files.iter().any(|f| *f == Path::new(&target))
        {
            drop_entry(&e.path());
            say(&format!(
                "removed the launcher entry for {}",
                Path::new(&target).display()
            ));
        }
    }
    let _ = Command::new("update-desktop-database")
        .arg("-q")
        .arg(apps_dir())
        .status();
    Ok(())
}

/// Delete an AppImage and its launcher entry.
pub fn remove(l: &Loose) -> Result<()> {
    std::fs::remove_file(&l.file).with_context(|| format!("deleting {}", l.file.display()))?;
    // its commands in ~/.local/bin (only the link there; the app's own folder stays)
    for h in &l.helpers {
        let _ = std::fs::remove_file(h);
    }
    if let Some(e) = &l.entry {
        drop_entry(e);
    }
    Ok(())
}

pub fn ls() {
    let all = list();
    if all.is_empty() {
        println!(
            " no AppImages in ~/AppImages (downloads ending in .AppImage go there by themselves)"
        );
        return;
    }
    let mut t = ui::new_table(&["", "app", "name", "version", "size", "commands", "file"]);
    for l in &all {
        let size = std::fs::metadata(&l.file)
            .map(|m| human_size(m.len()))
            .unwrap_or_default();
        t.add_row(vec![
            if l.entry.is_some() {
                Cell::new("●").fg(comfy_table::Color::Green)
            } else {
                Cell::new("…").fg(comfy_table::Color::Yellow)
            },
            Cell::new(&l.name).add_attribute(Attribute::Bold),
            Cell::new(&l.title),
            Cell::new(if l.version.is_empty() {
                "—"
            } else {
                &l.version
            }),
            Cell::new(size),
            Cell::new(
                l.helpers
                    .iter()
                    .filter_map(|h| h.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            Cell::new(l.file.file_name().unwrap_or_default().to_string_lossy()),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim(
            "● in the app launcher  … not yet (mx ap sync)  ·  mx remove <app>  ·  mx ap keep <app> = declare it in the config (finds its source)"
        )
    );
}

/// Scripts an AppImage installs to run itself (in ~/.local/bin, often a link into the
/// app's own folder): the resolved file, if it's a small text file.
fn script_text(entry: &Path) -> Option<(PathBuf, String)> {
    let real = std::fs::canonicalize(entry).ok()?;
    let meta = std::fs::metadata(&real).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&real).ok()?;
    if bytes.starts_with(b"\x7fELF") {
        return None;
    }
    Some((real, String::from_utf8(bytes).ok()?))
}

fn local_bin() -> Vec<PathBuf> {
    std::fs::read_dir(home().join(".local/bin"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}

/// ~/.local/bin entries whose script mentions this AppImage's file name.
fn helpers_of(file: &Path) -> Vec<PathBuf> {
    let Some(name) = file.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return vec![];
    };
    local_bin()
        .into_iter()
        .filter(|e| script_text(e).is_some_and(|(_, t)| t.contains(&name)))
        .collect()
}

/// After a move: point the app's helper scripts at the new path (only files in $HOME).
fn fix_helpers(old: &Path, new: &Path) -> Vec<PathBuf> {
    let (old, new) = (old.display().to_string(), new.display().to_string());
    let mut fixed = vec![];
    for e in local_bin() {
        let Some((real, text)) = script_text(&e) else {
            continue;
        };
        if real.starts_with(home())
            && text.contains(&old)
            && std::fs::write(&real, text.replace(&old, &new)).is_ok()
        {
            fixed.push(e);
        }
    }
    fixed
}
