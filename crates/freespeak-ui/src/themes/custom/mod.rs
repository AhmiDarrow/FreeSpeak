//! People's themes (docs/themes.md): packages anyone makes from `.rui` screens, Lua 5.4
//! scripts and art, loaded from the person's themes folder or sent by a space's host.
//!
//! - [`Registry`]: the custom themes on this device. Folders and `.fstheme` files in
//!   `<data>/themes/` are the person's own (`custom:<id>`); `<data>/themes/downloaded/<sha>/`
//!   holds packages spaces sent (`sha:<hash>`). It is scanned again when anything in the folder
//!   changes, so saving a file shows the change (the dev loop). A package that does not load
//!   is listed with its error, by file, line and column.
//! - [`api`]: the theme API, version 1: what a screen may bind and which elements it may use,
//!   the same list Lua scripts get. Versioned; docs/themes.md is its reference.
//! - [`lua`]: the Lua engine for RemedyUI's script protocol, over `freespeak-lua`'s sandbox.
//! - [`build`]: a theme's session screen from its `.rui` and scripts, after the checks no
//!   theme may skip (FreeSpeak's own controls present, trust strip FreeSpeak's).
//! - [`download`]: getting a space's custom theme from its host, with the member's say.

pub mod api;
pub mod art;
pub mod build;
pub mod download;
pub mod lua;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use freespeak_core::theme_pkg::{self, Package};

/// A custom theme's id held for the program's life (each id once), so it can stand beside
/// the built-ins' `&'static str` ids.
pub fn intern(id: &str) -> &'static str {
    static IDS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut set = IDS.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(s) = set.get(id) {
        return s;
    }
    let s: &'static str = Box::leak(id.to_owned().into_boxed_str());
    set.insert(s);
    s
}

/// Where a custom theme came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A folder in the themes folder: edited live.
    Folder,
    /// A `.fstheme` file in the themes folder (imported).
    File,
    /// Sent by a space's host, kept by its hash.
    Downloaded,
}

/// A custom theme that loaded and passed every check.
#[derive(Debug)]
pub struct Entry {
    /// `custom:<id>` or `sha:<hash>`.
    pub id: &'static str,
    pub pkg: Arc<Package>,
    pub origin: Origin,
    pub path: PathBuf,
    /// Its art, decoded once (not again for every screen built).
    pub art: std::cell::OnceCell<Rc<art::Art>>,
}

impl Entry {
    /// "Name 1.2 by Author".
    pub fn title(&self) -> String {
        let m = &self.pkg.manifest;
        let mut s = m.name.clone();
        if !m.version.is_empty() {
            s.push(' ');
            s.push_str(&m.version);
        }
        if !m.author.is_empty() {
            s.push_str(&crate::tf!(" by {}", m.author));
        }
        s
    }
}

/// The custom themes on this device.
#[derive(Debug, Default)]
pub struct Registry {
    pub themes: Vec<Rc<Entry>>,
    /// Themes that did not load: where, and why (file:line:col when it is in a file).
    pub broken: Vec<(PathBuf, String)>,
    stamp: u64,
    looked: Option<Instant>,
}

/// The folder of downloaded packages.
pub fn downloaded_dir(data_dir: &Path) -> PathBuf {
    freespeak_core::paths::DataDir::new(data_dir.to_path_buf()).themes().join("downloaded")
}

/// Where a downloaded package is kept.
pub fn cached_path(data_dir: &Path, sha: &str) -> PathBuf {
    downloaded_dir(data_dir).join(sha).join("theme.fstheme")
}

impl Registry {
    /// Reads every theme in `<data_dir>/themes`.
    pub fn scan(data_dir: &Path) -> Registry {
        let root = freespeak_core::paths::DataDir::new(data_dir.to_path_buf()).themes();
        let mut r = Registry { stamp: stamp(&root), looked: Some(Instant::now()), ..Registry::default() };
        let Ok(rd) = std::fs::read_dir(&root) else { return r };
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
        for p in paths {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_owned();
            if name.starts_with('.') || name == "downloaded" {
                continue;
            }
            let (origin, loaded) = if p.is_dir() {
                (Origin::Folder, Package::from_dir(&p).map_err(|e| e.to_string()))
            } else if name.ends_with(".fstheme") {
                (Origin::File, read_file(&p).and_then(|b| Package::from_bytes(&b).map_err(|e| e.to_string())))
            } else {
                continue;
            };
            let checked = loaded.and_then(|pkg| build::check_cached(&pkg).map(|()| pkg));
            match checked {
                Ok(pkg) => {
                    let id = format!("custom:{}", pkg.manifest.id);
                    if let Some(first) = seen.get(&id) {
                        r.broken.push((p.clone(), crate::tf!("Another theme here has the id {} ({}).", pkg.manifest.id, first.display())));
                        continue;
                    }
                    seen.insert(id.clone(), p.clone());
                    r.themes.push(Rc::new(Entry { id: intern(&id), pkg: Arc::new(pkg), origin, path: p, art: Default::default() }));
                }
                Err(e) => r.broken.push((p, e)),
            }
        }
        // Folders before files of the same id were taken first by the sort only when named
        // alike; keep the folder (the one being edited) in any case.
        if let Ok(rd) = std::fs::read_dir(downloaded_dir(data_dir)) {
            for ent in rd.flatten() {
                let sha = ent.file_name().to_string_lossy().into_owned();
                if !theme_pkg::is_sha_hex(&sha) {
                    continue;
                }
                let path = ent.path().join("theme.fstheme");
                let ok = read_file(&path)
                    .and_then(|b| {
                        let size = b.len() as u64;
                        theme_pkg::verify_download(&b, &sha, size).map_err(|e| e.to_string())
                    })
                    .and_then(|pkg| build::check_cached(&pkg).map(|()| pkg));
                match ok {
                    Ok(pkg) => r.themes.push(Rc::new(Entry { id: intern(&format!("sha:{sha}")), pkg: Arc::new(pkg), origin: Origin::Downloaded, path, art: Default::default() })),
                    // A cached package that no longer checks out (changed on disk) is dropped.
                    Err(_) => {
                        let _ = std::fs::remove_dir_all(ent.path());
                    }
                }
            }
        }
        r
    }

    /// The theme `id`.
    pub fn find(&self, id: &str) -> Option<&Rc<Entry>> {
        self.themes.iter().find(|t| t.id == id)
    }

    /// The person's own themes (not downloaded ones), in name order.
    pub fn own(&self) -> Vec<Rc<Entry>> {
        let mut v: Vec<_> = self.themes.iter().filter(|t| t.origin != Origin::Downloaded).cloned().collect();
        v.sort_by_key(|t| t.pkg.manifest.name.to_lowercase());
        v
    }

    /// Looks at the themes folder at most once a second; scans again when anything in it
    /// changed. True when it did.
    pub fn refresh(&mut self, data_dir: &Path) -> bool {
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        self.looked = Some(Instant::now());
        let root = freespeak_core::paths::DataDir::new(data_dir.to_path_buf()).themes();
        if stamp(&root) == self.stamp {
            return false;
        }
        *self = Registry::scan(data_dir);
        true
    }
}

fn read_file(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let limit = theme_pkg::MAX_PACKAGE_BYTES + 64 * 1024;
    let too_large = || crate::lang::t("The theme file is larger than a theme may be.").to_owned();
    let file = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

/// A fingerprint of every file's name, size and time under `root` (bounded).
fn stamp(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut n = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut ents: Vec<_> = rd.flatten().collect();
        ents.sort_by_key(std::fs::DirEntry::file_name);
        for e in ents {
            n += 1;
            if n > 20_000 {
                return h.finish();
            }
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            // The download's bookkeeping is not a theme change.
            if e.file_name() == "used.txt" {
                continue;
            }
            e.path().hash(&mut h);
            meta.len().hash(&mut h);
            meta.modified().ok().hash(&mut h);
            if meta.is_dir() && depth < 5 {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    h.finish()
}

/// Imports a theme (a `.fstheme` file or a theme folder) into the themes folder as one file,
/// after every check. Returns its id.
pub fn import(data_dir: &Path, from: &Path) -> Result<&'static str, String> {
    let pkg = if from.is_dir() { Package::from_dir(from).map_err(|e| e.to_string())? } else { Package::from_bytes(&read_file(from)?).map_err(|e| e.to_string())? };
    build::check(&pkg)?;
    let root = freespeak_core::paths::DataDir::new(data_dir.to_path_buf()).themes();
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dest = root.join(format!("{}.fstheme", pkg.manifest.id));
    freespeak_core::storage::atomic_write(&dest, &pkg.to_bytes()).map_err(|e| e.to_string())?;
    Ok(intern(&format!("custom:{}", pkg.manifest.id)))
}

/// The custom theme in the space's policy, as the id this device knows it by (`sha:<hash>`).
pub fn space_key(p: &freespeak_core::HostSettings) -> Option<String> {
    (p.theme.starts_with("custom:") && theme_pkg::is_sha_hex(&p.theme_sha256)).then(|| format!("sha:{}", p.theme_sha256))
}

/// The file naming the people's theme FreeSpeak is starting, until it has run a while.
fn marker(data_dir: &Path) -> PathBuf {
    data_dir.join("theme-starting")
}

/// How long a people's theme runs before FreeSpeak counts it as started.
pub const START_GRACE: Duration = Duration::from_secs(8);

/// Notes that `id` is starting: if FreeSpeak stops before [`started`], the next launch sets
/// it aside instead of starting it again (a theme that closes FreeSpeak can't keep doing so).
pub fn starting(data_dir: &Path, id: &str) {
    let _ = std::fs::write(marker(data_dir), id);
}

/// `id` ran a while: clears its note.
pub fn started(data_dir: &Path, id: &str) {
    let p = marker(data_dir);
    if std::fs::read_to_string(&p).is_ok_and(|s| s == id) {
        let _ = std::fs::remove_file(p);
    }
}

/// FreeSpeak is closing as asked: whatever was starting didn't close it.
pub fn closing(data_dir: &Path) {
    let _ = std::fs::remove_file(marker(data_dir));
}

/// The people's theme FreeSpeak was starting when it last stopped, if any; the note is
/// cleared, so the theme is set aside for one launch and may be chosen again.
pub fn crashed_last_time(data_dir: &Path) -> Option<String> {
    let p = marker(data_dir);
    let id = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    let ok = (id.starts_with("custom:") || id.starts_with("sha:")) && id.len() <= 160 && id.chars().all(|c| c.is_ascii_graphic());
    ok.then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fs-custom-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("themes")).unwrap();
        d
    }

    /// Red team (November 2026, finding 10): a theme that closes FreeSpeak while starting is
    /// set aside on the next launch, once; a theme that ran a while, or a FreeSpeak that
    /// closed as asked, leaves nothing behind.
    #[test]
    fn a_theme_that_closed_freespeak_is_set_aside_next_launch_once() {
        let d = temp("marker");
        starting(&d, "custom:boom");
        assert_eq!(crashed_last_time(&d).as_deref(), Some("custom:boom"));
        assert_eq!(crashed_last_time(&d), None, "only the next launch");
        starting(&d, "custom:fine");
        started(&d, "custom:other");
        started(&d, "custom:fine");
        assert_eq!(crashed_last_time(&d), None);
        starting(&d, "custom:quit");
        closing(&d);
        assert_eq!(crashed_last_time(&d), None);
        std::fs::write(d.join("theme-starting"), "traditional\nanything").unwrap();
        assert_eq!(crashed_last_time(&d), None, "only a people's theme's id is read back");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_example_theme_loads_and_a_broken_one_says_where() {
        let d = temp("scan");
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/themes/lantern");
        let pkg = Package::from_dir(&example).unwrap();
        std::fs::write(d.join("themes/lantern.fstheme"), pkg.to_bytes()).unwrap();
        let broken = d.join("themes/broken");
        std::fs::create_dir_all(broken.join("screens")).unwrap();
        std::fs::write(broken.join("theme.toml"), "id = \"broken\"\nname = \"Broken\"\napi = 1\n").unwrap();
        std::fs::write(broken.join("screens/session.rui"), "column {\n  mic_button()\n  nonsense(\n}\n").unwrap();
        let r = Registry::scan(&d);
        assert!(r.find("custom:lantern").is_some(), "{:?}", r.broken);
        let (_, why) = r.broken.iter().find(|(p, _)| p.ends_with("broken")).expect("the broken theme is listed");
        assert!(why.contains("screens/session.rui:"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_changed_folder_is_scanned_again() {
        let d = temp("refresh");
        let mut r = Registry::scan(&d);
        r.looked = None;
        assert!(!r.refresh(&d));
        r.looked = None;
        std::fs::write(d.join("themes/x.fstheme"), b"nope").unwrap();
        assert!(r.refresh(&d));
        assert_eq!(r.broken.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tampered_cache_is_dropped() {
        let d = temp("cache");
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/themes/lantern");
        let pkg = Package::from_dir(&example).unwrap();
        let path = cached_path(&d, &pkg.sha_hex());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = pkg.to_bytes();
        std::fs::write(&path, &bytes).unwrap();
        assert!(Registry::scan(&d).find(&format!("sha:{}", pkg.sha_hex())).is_some());
        let n = bytes.len() - 1;
        bytes[n] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(Registry::scan(&d).find(&format!("sha:{}", pkg.sha_hex())).is_none());
        assert!(!path.exists(), "dropped");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// `freespeak theme check <folder|file>` and `freespeak theme pack <folder> [out]`: the theme
/// dev loop from a terminal. Returns what to print, or every problem with its file and line.
pub fn cli(args: &[String]) -> Result<String, String> {
    let usage = || "usage: freespeak theme check <folder|file.fstheme> | freespeak theme pack <folder> [out.fstheme]".to_owned();
    let (cmd, path) = (args.first().ok_or_else(usage)?, Path::new(args.get(1).ok_or_else(usage)?));
    let pkg = if path.is_dir() { Package::from_dir(path).map_err(|e| e.to_string())? } else { Package::from_bytes(&read_file(path)?).map_err(|e| e.to_string())? };
    build::check(&pkg)?;
    let m = &pkg.manifest;
    let about = format!("{} {} ({}), {} bytes, sha256 {}", m.name, m.version, m.id, pkg.size(), pkg.sha_hex());
    match cmd.as_str() {
        "check" => Ok(format!("ok: {about}")),
        "pack" => {
            let out = args.get(2).map_or_else(|| PathBuf::from(format!("{}.fstheme", m.id)), PathBuf::from);
            freespeak_core::storage::atomic_write(&out, &pkg.to_bytes()).map_err(|e| e.to_string())?;
            Ok(format!("packed {} -> {}", about, out.display()))
        }
        _ => Err(usage()),
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn check_and_pack_the_example() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/themes/lantern");
        let out = std::env::temp_dir().join(format!("fs-pack-{}.fstheme", std::process::id()));
        let ok = cli(&["check".into(), example.display().to_string()]).unwrap();
        assert!(ok.starts_with("ok: Lantern Night"), "{ok}");
        cli(&["pack".into(), example.display().to_string(), out.display().to_string()]).unwrap();
        assert!(cli(&["check".into(), out.display().to_string()]).is_ok(), "the packed file checks too");
        assert!(cli(&["frob".into(), out.display().to_string()]).is_err());
        let _ = std::fs::remove_file(out);
    }
}
