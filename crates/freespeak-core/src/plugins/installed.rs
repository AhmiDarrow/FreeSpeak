//! The plugins a member added, as their app keeps them: `<data>/plugins/<id>/` holds
//! `plugin.lua` (the source as added), `state` (what was approved, on or off, why it was
//! paused, its settings) and `store` (its own values).

use std::path::{Path, PathBuf};

use super::{Grant, Manifest};
use crate::error::{Error, Result};

/// One added plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub manifest: Manifest,
    pub source: String,
    pub grant: Grant,
    pub enabled: bool,
    pub paused: Option<String>,
    pub settings: Vec<(String, String)>,
}

/// Where a data directory keeps its plugins.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

fn one(dir: &Path, id: &str) -> PathBuf {
    dir.join(id)
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, false) => out.push(c),
            _ => match chars.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            },
        }
    }
    out
}

impl Installed {
    fn state(&self) -> String {
        let mut out = String::from("# FreeSpeak plugin\n");
        out.push_str(&format!("grant={}\n", self.grant.format()));
        out.push_str(&format!("enabled={}\n", if self.enabled { "yes" } else { "no" }));
        if let Some(p) = &self.paused {
            out.push_str(&format!("paused={}\n", escape(p)));
        }
        for (k, v) in &self.settings {
            out.push_str(&format!("set.{}={}\n", escape(k), escape(v)));
        }
        out
    }

    /// Save what can change after it was added (not its source).
    pub fn save(&self, dir: &Path) -> Result<()> {
        let d = one(dir, &self.manifest.id);
        std::fs::create_dir_all(&d)?;
        crate::storage::atomic_write(&d.join("state"), self.state().as_bytes())?;
        Ok(())
    }
}

/// Read every added plugin; one that no longer reads is named with why.
pub fn list(dir: &Path) -> (Vec<Installed>, Vec<String>) {
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else { return (out, problems) };
    let mut names: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect();
    names.sort();
    for d in names {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(source) = std::fs::read_to_string(d.join("plugin.lua")) else { continue };
        let manifest = match Manifest::read(&source) {
            Ok(m) if m.id == name => m,
            Ok(_) => {
                problems.push(format!("{name}: its id does not match its folder"));
                continue;
            }
            Err(e) => {
                problems.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut p = Installed { manifest, source, grant: Grant::default(), enabled: true, paused: None, settings: Vec::new() };
        for line in std::fs::read_to_string(d.join("state")).unwrap_or_default().lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "grant" => p.grant = Grant::parse(v),
                "enabled" => p.enabled = v.trim() == "yes",
                "paused" => p.paused = Some(unescape(v)),
                k if k.starts_with("set.") => p.settings.push((unescape(&k[4..]), unescape(v))),
                _ => {}
            }
        }
        out.push(p);
    }
    (out, problems)
}

/// Add a plugin (or update one with the same id) with what the member approved. An update
/// keeps its settings and store; one that asks for more than `grant` gives is refused, as
/// the member has to be asked first.
pub fn add(dir: &Path, source: &str, grant: &Grant) -> Result<Installed> {
    let manifest = Manifest::read(source)?;
    if !manifest.more_than(grant).is_empty() {
        return Err(Error::protocol("This plugin asks for more than was approved"));
    }
    let d = one(dir, &manifest.id);
    std::fs::create_dir_all(&d)?;
    let old = list(dir).0.into_iter().find(|p| p.manifest.id == manifest.id);
    let settings = old.map(|o| o.settings).unwrap_or_default();
    crate::storage::atomic_write(&d.join("plugin.lua"), source.as_bytes())?;
    let p = Installed { grant: Grant { permissions: grant.permissions.iter().copied().filter(|x| manifest.permissions.contains(x)).collect(), web: grant.web.iter().filter(|h| manifest.web.contains(h)).cloned().collect() }, manifest, source: source.to_string(), enabled: true, paused: None, settings };
    p.save(dir)?;
    Ok(p)
}

/// Remove a plugin and everything it kept.
pub fn remove(dir: &Path, id: &str) -> Result<()> {
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        return Err(Error::protocol("not a plugin"));
    }
    let d = one(dir, id);
    if d.exists() {
        std::fs::remove_dir_all(d)?;
    }
    Ok(())
}

/// Its saved store.
pub fn read_store(dir: &Path, id: &str) -> String {
    std::fs::read_to_string(one(dir, id).join("store")).unwrap_or_default()
}

pub fn write_store(dir: &Path, id: &str, text: &str) -> Result<()> {
    let d = one(dir, id);
    if !d.is_dir() {
        return Ok(());
    }
    crate::storage::atomic_write(&d.join("store"), text.as_bytes())?;
    Ok(())
}
