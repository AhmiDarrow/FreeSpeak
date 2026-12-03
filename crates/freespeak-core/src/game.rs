//! Game server file area: persistent, versioned packs a host publishes
//! (mods, configs, maps) for members to download. Bytes travel on the same
//! chunked E2E transfer path as other large files.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::storage::atomic_write;
use crate::transfer::{self, sha256_file};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameEntry {
    pub key: String,
    pub version: String,
    pub filename: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl GameEntry {
    pub fn sha_hex(&self) -> String {
        self.sha256.iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameIndex {
    pub entries: Vec<GameEntry>,
}

impl GameIndex {
    pub fn get(&self, key: &str) -> Option<&GameEntry> {
        self.entries.iter().find(|e| e.key == key)
    }

    pub fn upsert(&mut self, entry: GameEntry) {
        if let Some(ex) = self.entries.iter_mut().find(|e| e.key == entry.key) {
            *ex = entry;
        } else {
            self.entries.push(entry);
        }
        self.entries.sort_by(|a, b| a.key.cmp(&b.key));
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# FreeSpeak game index. Versions are assigned by the host.\n");
        for e in &self.entries {
            out.push_str(&format!(
                "{},{},{},{},{}\n",
                escape(&e.key),
                escape(&e.version),
                escape(&e.filename),
                e.size,
                e.sha_hex()
            ));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_INDEX_BYTES {
            return Err(Error::protocol("game index is too large"));
        }
        let mut entries = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if entries.len() >= MAX_INDEX_ENTRIES {
                return Err(Error::protocol("game index has too many entries"));
            }
            let [key, version, filename, size, sha]: [String; 5] = split_fields(line)
                .try_into()
                .map_err(|_| Error::protocol("invalid game index line"))?;
            let sha = parse_sha(&sha)?;
            let size: u64 = size
                .parse()
                .map_err(|_| Error::protocol("invalid game entry size"))?;
            entries.push(GameEntry { key, version, filename, size, sha256: sha });
        }
        Ok(Self { entries })
    }
}

/// Entries and bytes in one game index.
pub const MAX_INDEX_ENTRIES: usize = 2048;
pub const MAX_INDEX_BYTES: usize = 512 * 1024;

pub fn index_path(root: &Path) -> PathBuf {
    root.join("index.txt")
}

/// A game file may not take the place of the index, the owners list or their temporary files.
fn reserved_name(filename: &str) -> bool {
    let l = filename.trim().trim_end_matches(['.', ' ']).to_ascii_lowercase();
    ["index.txt", "index.tmp", "index.txt.tmp", OWNERS_FILE, "owners.tmp", "owners.txt.tmp"].contains(&l.as_str())
}

/// Who published each key, kept beside the index on the host only (members never see it).
const OWNERS_FILE: &str = "owners.txt";
/// The owner the host's own files are recorded under: never a member's fingerprint.
pub const HOST_OWNER: &str = "host";

fn load_owners(root: &Path) -> std::collections::HashMap<String, String> {
    let text = fs::read_to_string(root.join(OWNERS_FILE)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f = split_fields(l);
            (f.len() == 2).then(|| (f[0].clone(), f[1].clone()))
        })
        .collect()
}

/// [`publish`], by `owner` (a member's fingerprint, or [`HOST_OWNER`]). A member may add a
/// new key or replace their own; the host may replace anything. A key published before
/// owners were kept is the host's.
pub fn publish_as(root: &Path, key: &str, src: &Path, version: Option<&str>, owner: &str) -> Result<GameEntry> {
    let mut owners = load_owners(root);
    if owner != HOST_OWNER {
        let existing = load(root)?.get(key).is_some();
        match owners.get(key) {
            Some(o) if o == owner => {}
            None if !existing => {}
            _ => return Err(Error::protocol("that game file is someone else's")),
        }
    }
    let entry = publish(root, key, src, version)?;
    owners.insert(key.to_owned(), owner.to_owned());
    let mut keys: Vec<&String> = owners.keys().collect();
    keys.sort();
    let text: String = keys.into_iter().map(|k| format!("{},{}\n", escape(k), escape(&owners[k]))).collect();
    atomic_write(&root.join(OWNERS_FILE), text.as_bytes()).map_err(|e| Error::storage(format!("game owners: {e}")))?;
    Ok(entry)
}

pub fn file_path(root: &Path, filename: &str) -> Result<PathBuf> {
    if reserved_name(filename) {
        return Err(Error::protocol("that name is reserved for the game index"));
    }
    transfer::contained_join(root, filename)
}

pub fn load(root: &Path) -> Result<GameIndex> {
    let p = index_path(root);
    if !p.exists() {
        return Ok(GameIndex::default());
    }
    let text = fs::read_to_string(p).map_err(|e| Error::storage(format!("game index: {e}")))?;
    GameIndex::parse(&text)
}

pub fn save(root: &Path, index: &GameIndex) -> Result<()> {
    fs::create_dir_all(root).map_err(|e| Error::storage(format!("game: {e}")))?;
    atomic_write(&index_path(root), index.to_text().as_bytes())
        .map_err(|e| Error::storage(format!("game index: {e}")))
}

/// Publish a new version of `key` from a local file. The version string is
/// the first 12 hex digits of the content hash unless `version` is set.
pub fn publish(root: &Path, key: &str, src: &Path, version: Option<&str>) -> Result<GameEntry> {
    validate_key(key)?;
    let filename = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::protocol("invalid game file name"))?;
    let dest = file_path(root, filename)?;
    let mut index = load(root)?;
    // A file belongs to one key. Writing another key's file would change
    // what that key serves under its published hash. Case is ignored, as
    // Windows and macOS file systems ignore it.
    if index.entries.iter().any(|e| e.key != key && e.filename.eq_ignore_ascii_case(filename)) {
        return Err(Error::protocol("another game file already uses that file name"));
    }
    // Before anything is written: a full index must not leave a file behind.
    let previous = index.entries.iter().find(|e| e.key == key).map(|e| e.filename.clone());
    if previous.is_none() && index.entries.len() >= MAX_INDEX_ENTRIES {
        return Err(Error::protocol("the game index is full"));
    }
    let storage = |e: std::io::Error| Error::storage(format!("game: {e}"));
    fs::create_dir_all(root).map_err(storage)?;
    if src != dest {
        // Streamed beside the destination, synced, then renamed into place: a large pack is
        // never held in memory, and a crash leaves the old version whole.
        let part = dest.with_file_name(format!(".{filename}.part"));
        let copied = fs::copy(src, &part)
            .and_then(|_| fs::OpenOptions::new().write(true).open(&part)?.sync_all())
            .and_then(|()| fs::rename(&part, &dest));
        if let Err(e) = copied {
            let _ = fs::remove_file(&part);
            return Err(storage(e));
        }
    }
    // What is served is what was copied: hash the published file itself.
    let sha = sha256_file(&dest)?;
    let size = fs::metadata(&dest).map_err(storage)?.len();
    let version = version
        .map(|s| s.to_string())
        .unwrap_or_else(|| sha.iter().take(6).map(|b| format!("{b:02x}")).collect());
    let entry = GameEntry {
        key: key.to_string(),
        version,
        filename: filename.to_string(),
        size,
        sha256: sha,
    };
    index.upsert(entry.clone());
    save(root, &index)?;
    // A key published under a new file name drops its old file, so republishing cannot
    // fill the disk.
    if let Some(old) = previous.filter(|old| !old.eq_ignore_ascii_case(filename)) {
        if let Ok(path) = file_path(root, &old) {
            let _ = fs::remove_file(path);
        }
    }
    Ok(entry)
}

pub fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 128 {
        return Err(Error::protocol("invalid game pack key"));
    }
    if key.starts_with('/') || key.contains("..") || key.contains('\0') {
        return Err(Error::protocol("invalid game pack key"));
    }
    Ok(())
}

fn parse_sha(s: &str) -> Result<[u8; 32]> {
    let s = s.trim();
    // ASCII is checked first: the loop below slices two bytes at a time, and a
    // multi-byte character would put a slice in the middle of it.
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::protocol("game sha256 must be 64 hex characters"));
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|_| Error::protocol("invalid sha256 hex"))?;
    }
    Ok(out)
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(',', "\\,")
}

/// An index line's fields, split on commas that `escape` did not escape, and unescaped.
fn split_fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.last_mut().unwrap().extend(chars.next()),
            ',' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn republishing_under_a_new_name_removes_the_old_file() {
        let root = std::env::temp_dir().join(format!("fs-game-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        let a1 = src.join("a1.pak");
        fs::write(&a1, b"one").unwrap();
        publish(&root, "maps/x", &a1, None).unwrap();
        let a2 = src.join("a2.pak");
        fs::write(&a2, b"two").unwrap();
        let e = publish(&root, "maps/x", &a2, None).unwrap();
        assert!(!root.join("a1.pak").exists(), "the key's old file is gone");
        assert_eq!(fs::read(root.join("a2.pak")).unwrap(), b"two");
        assert_eq!(e.sha256, sha256_file(&root.join("a2.pak")).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn publish_versions_and_roundtrip() {
        let root = std::env::temp_dir().join(format!("fs-game-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let a = root.join("map.bin");
        fs::write(&a, b"map-v1").unwrap();
        let e1 = publish(&root, "maps/forest", &a, Some("1")).unwrap();
        fs::write(&a, b"map-v2-more").unwrap();
        let e2 = publish(&root, "maps/forest", &a, Some("2")).unwrap();
        assert_eq!(e1.key, e2.key);
        assert_ne!(e1.sha256, e2.sha256);
        assert_eq!(e2.version, "2");
        let loaded = load(&root).unwrap();
        assert_eq!(loaded.get("maps/forest").unwrap().version, "2");
        let text = loaded.to_text();
        assert_eq!(GameIndex::parse(&text).unwrap(), loaded);
        assert!(validate_key("../x").is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn one_key_cannot_overwrite_another_keys_file() {
        let root = std::env::temp_dir().join(format!("fs-game-own-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        let mine = src.join("forest.pak");
        fs::write(&mine, b"the host's forest").unwrap();
        let entry = publish(&root, "maps/forest", &mine, None).unwrap();

        // Someone else's upload with the same name, in any case, is refused.
        let theirs = src.join("Forest.PAK");
        fs::write(&theirs, b"not the forest").unwrap();
        assert!(publish(&root, "uploads/forest", &theirs, None).is_err());
        let index = load(&root).unwrap();
        assert_eq!(index.get("maps/forest"), Some(&entry));
        let served = crate::space::resolve_game_file(&root, &index, "maps/forest").expect("served as published");
        assert_eq!(fs::read(served).unwrap(), b"the host's forest");

        // A file changed behind the index is not served under its old hash.
        fs::write(file_path(&root, "forest.pak").unwrap(), b"changed").unwrap();
        assert!(crate::space::resolve_game_file(&root, &index, "maps/forest").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_member_replaces_only_their_own_game_files() {
        let root = std::env::temp_dir().join(format!("fs-game-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        let cfg = src.join("server.cfg");
        fs::write(&cfg, b"the host's config").unwrap();
        let hosts = publish_as(&root, "server.cfg", &cfg, None, HOST_OWNER).unwrap();
        fs::write(&cfg, b"mallory's config").unwrap();
        assert!(publish_as(&root, "server.cfg", &cfg, None, "aa:bb").is_err(), "a member replaced the host's file");
        assert_eq!(load(&root).unwrap().get("server.cfg"), Some(&hosts));
        // Their own new file, and a new version of it; not someone else's.
        let map = src.join("map.pak");
        fs::write(&map, b"v1").unwrap();
        publish_as(&root, "map.pak", &map, None, "aa:bb").unwrap();
        fs::write(&map, b"v2").unwrap();
        publish_as(&root, "map.pak", &map, None, "aa:bb").unwrap();
        assert!(publish_as(&root, "map.pak", &map, None, "cc:dd").is_err());
        // A file published before owners were kept is the host's.
        let old = src.join("old.pak");
        fs::write(&old, b"old").unwrap();
        publish(&root, "old.pak", &old, None).unwrap();
        assert!(publish_as(&root, "old.pak", &old, None, "aa:bb").is_err());
        // The owners list is not a name a game file may take.
        assert!(file_path(&root, "owners.txt").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_remembered_hash_still_notices_a_same_size_change() {
        let root = std::env::temp_dir().join(format!("fs-game-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let src = root.join("pack.bin");
        fs::write(&src, b"version one").unwrap();
        publish(&root, "pack", &src, None).unwrap();
        let index = load(&root).unwrap();
        assert!(crate::space::resolve_game_file(&root, &index, "pack").is_some());
        assert!(crate::space::resolve_game_file(&root, &index, "pack").is_some(), "again, from the remembered hash");
        // Same size, new contents, a later change time.
        fs::write(&src, b"version two").unwrap();
        let f = fs::File::options().write(true).open(&src).unwrap();
        f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        drop(f);
        assert!(crate::space::resolve_game_file(&root, &index, "pack").is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn commas_and_backslashes_in_names_survive_the_index() {
        let e = GameEntry {
            key: "maps/a,b\\c".into(),
            version: "1,2".into(),
            filename: "x,y.pak".into(),
            size: 7,
            sha256: [0xab; 32],
        };
        let index = GameIndex { entries: vec![e] };
        assert_eq!(GameIndex::parse(&index.to_text()).unwrap(), index);
    }

    #[test]
    fn a_hostile_index_is_an_error_not_a_panic() {
        // 64 bytes, but made of multi-byte characters: slicing it used to panic.
        let odd = "\u{00E9}".repeat(32);
        assert_eq!(odd.len(), 64);
        assert!(GameIndex::parse(&format!("k,v,f.bin,1,{odd}")).is_err());
        assert!(GameIndex::parse(&format!("k,v,f.bin,1,{}", "g".repeat(64))).is_err());
        assert!(GameIndex::parse(&format!("k,v,f.bin,1,{}", "a".repeat(64))).is_ok());

        let line = format!("k,v,f.bin,1,{}\n", "a".repeat(64));
        assert!(GameIndex::parse(&line.repeat(MAX_INDEX_ENTRIES + 1)).is_err());
        assert!(GameIndex::parse(&"#".repeat(MAX_INDEX_BYTES + 1)).is_err());
    }

    #[test]
    fn a_game_file_cannot_take_the_place_of_the_index() {
        let root = std::env::temp_dir().join(format!("fs-game-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for name in ["index.txt", "INDEX.TXT", "index.txt.", "index.tmp", "index.txt.tmp"] {
            assert!(file_path(&root, name).is_err(), "{name}");
            let src = root.join("upload").join(name.trim_end_matches('.'));
            std::fs::create_dir_all(src.parent().unwrap()).unwrap();
            std::fs::write(&src, b"k,v,f,1,zz").unwrap();
            assert!(publish(&root, "pack", &src, None).is_err(), "{name}");
        }
        assert!(file_path(&root, "level1.pak").is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }
}
