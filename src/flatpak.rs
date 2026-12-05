//! Flatpaks by short name: `sober` means org.vinegarhq.Sober. Search goes to Flathub's
//! web API, so it works without a local appstream cache.
use crate::sys::{capture, have};
use crate::ui::{self, dim};
use anyhow::{Context, Result, bail};
use comfy_table::{Attribute, Cell};
use std::process::Command;

pub struct Hit {
    pub id: String,
    pub summary: String,
}

/// "org.vinegarhq.Sober" -> "sober"
pub fn short(id: &str) -> String {
    id.rsplit('.').next().unwrap_or(id).to_lowercase()
}

pub fn search(query: &str) -> Result<Vec<Hit>> {
    let body = serde_json::json!({ "query": query }).to_string();
    let out = capture(
        Command::new("curl")
            .args([
                "-sSf",
                "--max-time",
                "20",
                "-X",
                "POST",
                "-H",
                "Content-Type: application/json",
                "-d",
            ])
            .arg(&body)
            .arg("https://flathub.org/api/v2/search"),
    )
    .context("searching Flathub")?;
    let v: serde_json::Value = serde_json::from_str(&out).context("Flathub's answer")?;
    Ok(v["hits"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    Some(Hit {
                        id: h["app_id"].as_str()?.to_string(),
                        summary: h["summary"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// A short name (or a full id) -> the app id. Asks when several apps share the name.
pub fn resolve(name: &str) -> Result<String> {
    if name.contains('.') {
        return Ok(name.to_string());
    }
    let hits = search(name)?;
    let want = name.to_lowercase();
    let exact: Vec<&Hit> = hits.iter().filter(|h| short(&h.id) == want).collect();
    let (pool, question): (Vec<&Hit>, String) = match exact.len() {
        1 => return Ok(exact[0].id.clone()),
        0 if hits.is_empty() => bail!("nothing on Flathub matches '{name}'"),
        0 => (
            hits.iter().take(12).collect(),
            format!("no flatpak is called '{name}'; which one?"),
        ),
        _ => (
            exact,
            format!("several flatpaks are called '{name}'; which one?"),
        ),
    };
    let rows: Vec<Vec<String>> = pool
        .iter()
        .map(|h| vec![short(&h.id), h.id.clone(), ui::truncate(&h.summary, 50)])
        .collect();
    let i = ui::pick(&question, &["name", "id", "about"], &rows, false)?[0];
    Ok(pool[i].id.clone())
}

/// Flatpaks installed on this machine: (id, name, version, "user"/"system")
pub fn installed() -> Vec<(String, String, String, String)> {
    if !have("flatpak") {
        return vec![];
    }
    capture(Command::new("flatpak").args([
        "list",
        "--app",
        "--columns=application,name,version,installation",
    ]))
    .unwrap_or_default()
    .lines()
    .filter_map(|l| {
        let mut f = l.split('\t').map(str::trim);
        Some((
            f.next()?.to_string(),
            f.next()?.to_string(),
            f.next().unwrap_or("").to_string(),
            f.next().unwrap_or("").to_string(),
        ))
    })
    .filter(|(id, ..)| !id.is_empty())
    .collect()
}

/// Uninstall a flatpak that the config doesn't manage.
pub fn uninstall(id: &str) -> Result<()> {
    let installation = installed()
        .into_iter()
        .find(|f| f.0 == id)
        .map(|f| f.3)
        .unwrap_or_default();
    let mut c = Command::new("flatpak");
    c.args(["uninstall", "--noninteractive"]);
    if installation == "user" {
        c.arg("--user");
    } else if installation == "system" {
        c.arg("--system");
    }
    crate::progress::command_box(
        &format!("uninstalling {id}"),
        c.arg(id),
        crate::progress::Watch::default(),
    )
    .map(drop)
}

pub fn print_search(query: &str, in_catalog: &dyn Fn(&str) -> bool) -> Result<()> {
    let mut hits = search(query)?;
    let q = query.to_lowercase();
    hits.sort_by_key(|h| (short(&h.id) != q, !short(&h.id).starts_with(&q)));
    if hits.is_empty() {
        println!(" nothing on Flathub matches '{query}'");
        return Ok(());
    }
    let mut t = ui::new_table(&["", "name", "id", "about"]);
    for h in hits.iter().take(25) {
        t.add_row(vec![
            if in_catalog(&h.id) {
                Cell::new("●").fg(comfy_table::Color::Green)
            } else {
                Cell::new("")
            },
            Cell::new(short(&h.id)).add_attribute(Attribute::Bold),
            Cell::new(&h.id),
            Cell::new(ui::truncate(&h.summary, 60)),
        ]);
    }
    println!("{t}");
    println!(
        " {}",
        dim("add one: mx fk add <name> -p <profile>   (asks if the name is ambiguous)")
    );
    Ok(())
}
