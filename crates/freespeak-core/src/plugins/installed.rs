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

/// A plugin folder as saved, before its source runs to say what it is. The manifest is
/// only in the Lua source (the table it returns), so knowing it means running that.
pub(super) struct Saved {
    /// Its folder's name, which is its id.
    pub name: String,
    pub source: String,
    pub grant: Grant,
    pub enabled: bool,
    pub paused: Option<String>,
    pub settings: Vec<(String, String)>,
}

fn saved_one(d: &Path) -> Option<Saved> {
    let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let source = std::fs::read_to_string(d.join("plugin.lua")).ok()?;
    let mut p = Saved { name, source, grant: Grant::default(), enabled: true, paused: None, settings: Vec::new() };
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
    Some(p)
}

/// Every added plugin's folder, read without running any of them.
pub(super) fn saved(dir: &Path) -> Vec<Saved> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect();
    names.sort();
    names.iter().filter_map(|d| saved_one(d)).collect()
}

/// What a saved plugin is (runs its top level, as [`Manifest::read`] does).
fn installed(s: Saved) -> std::result::Result<Installed, String> {
    let name = s.name;
    match Manifest::read(&s.source) {
        Ok(manifest) if manifest.id == name => Ok(Installed { manifest, source: s.source, grant: s.grant, enabled: s.enabled, paused: s.paused, settings: s.settings }),
        Ok(_) => Err(format!("{name}: its id does not match its folder")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Read every added plugin; one that no longer reads is named with why.
pub fn list(dir: &Path) -> (Vec<Installed>, Vec<String>) {
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for s in saved(dir) {
        match installed(s) {
            Ok(p) => out.push(p),
            Err(why) => problems.push(why),
        }
    }
    (out, problems)
}

/// One added plugin, reading (and running) only its own folder. `id` is a manifest's,
/// already checked to be small letters, digits and dashes.
fn get(dir: &Path, id: &str) -> Option<Installed> {
    saved_one(&one(dir, id)).and_then(|s| installed(s).ok())
}

/// Mark a plugin paused with why, rewriting only its `state` (none of it runs).
pub fn set_paused(dir: &Path, id: &str, why: &str) -> Result<()> {
    let d = one(dir, id);
    if !d.join("plugin.lua").is_file() {
        return Ok(());
    }
    let old = std::fs::read_to_string(d.join("state")).unwrap_or_else(|_| "# FreeSpeak plugin\n".into());
    let mut out: String = old.lines().filter(|l| !l.starts_with("paused=")).flat_map(|l| [l, "\n"]).collect();
    out.push_str(&format!("paused={}\n", escape(why)));
    crate::storage::atomic_write(&d.join("state"), out.as_bytes())?;
    Ok(())
}

/// Add a plugin (or update one with the same id) with what the member approved. An update
/// keeps its settings and store; one that asks for more than `grant` gives is refused, as
/// the member has to be asked first (what an earlier version asked for and the member
/// switched off may stay off).
pub fn add(dir: &Path, source: &str, grant: &Grant) -> Result<Installed> {
    let manifest = Manifest::read(source)?;
    let old = get(dir, &manifest.id);
    let mut cover = grant.clone();
    if let Some(o) = &old {
        cover.permissions.extend(o.manifest.permissions.iter().copied());
        cover.web.extend(o.manifest.web.iter().cloned());
    }
    if !manifest.more_than(&cover).is_empty() {
        return Err(Error::protocol("This plugin asks for more than was approved"));
    }
    let d = one(dir, &manifest.id);
    std::fs::create_dir_all(&d)?;
    let settings = old.map(|o| o.settings).unwrap_or_default();
    crate::storage::atomic_write(&d.join("plugin.lua"), source.as_bytes())?;
    let p = Installed { grant: Grant { permissions: grant.permissions.iter().copied().filter(|x| manifest.permissions.contains(x)).collect(), web: grant.web.iter().filter(|h| manifest.web.contains(h)).cloned().collect() }, manifest, source: source.to_string(), enabled: true, paused: None, settings };
    p.save(dir)?;
    Ok(p)
}

/// What approving `manifest` grants: everything it asks for when it is new; for an update,
/// what the member left on, plus only what the earlier version did not ask for (so a
/// switch they turned off stays off).
pub fn approved_for(dir: &Path, manifest: &Manifest) -> Grant {
    let Some(old) = get(dir, &manifest.id) else { return manifest.grant_all() };
    let new = manifest.more_than(&old.manifest.grant_all());
    let mut g = old.grant;
    g.permissions.extend(new.permissions);
    g.permissions.sort();
    g.web.extend(new.web);
    g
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

#[cfg(test)]
mod tests {
    use super::*;

    fn source(version: &str, permissions: &str, web: &str) -> String {
        format!("return {{ id = \"t\", name = \"Test\", version = \"{version}\", permissions = {{ {permissions} }}, web = {{ {web} }}, commands = {{ {{ name = \"go\" }} }} }}")
    }

    #[test]
    fn an_update_keeps_what_was_switched_off_and_asks_only_what_is_new() {
        let dir = std::env::temp_dir().join(format!("fs-plugin-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let v1 = source("1", "\"messages\", \"notify\"", "\"a.example.com\", \"b.example.com\"");
        let m1 = Manifest::read(&v1).unwrap();
        assert_eq!(approved_for(&dir, &m1), m1.grant_all(), "a new plugin gets what it was approved for");
        let mut p = add(&dir, &v1, &approved_for(&dir, &m1)).unwrap();
        // The member turns notify and one host off.
        p.grant = Grant::parse("messages web:a.example.com");
        p.save(&dir).unwrap();
        let v2 = source("2", "\"messages\", \"notify\", \"send\"", "\"a.example.com\", \"b.example.com\", \"c.example.com\"");
        let m2 = Manifest::read(&v2).unwrap();
        let p2 = add(&dir, &v2, &approved_for(&dir, &m2)).unwrap();
        assert_eq!(p2.grant, Grant::parse("messages send web:a.example.com web:c.example.com"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
