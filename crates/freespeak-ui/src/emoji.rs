//! FreeSpeak's own emoji and stickers: pictures of the glyphs at the size shown, reaction
//! chips, `:name` completion, recent picks and the user's sticker folder.

use crate::lang::t;
use crate::tf;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use freespeak_core::art::{self, Glyph, Seg};
use freespeak_core::bots::MessageId;
use remedy_ui::paint::Image;

pub const MAX_RECENT: usize = 32;
/// Distinct reactions shown on one message.
pub const MAX_REACTIONS: usize = 20;
/// Longest reaction token accepted from the wire.
pub const MAX_REACTION_BYTES: usize = 64;
pub const STICKER_POINTS: f32 = 132.0;
pub const JUMBO_POINTS: f32 = 44.0;
/// Stickers kept in the user's own folder.
const MAX_MINE: usize = 512;

pub struct UserSticker {
    pub name: String,
    pub source: String,
    glyph: Glyph,
}

/// One reaction under a message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chip {
    pub emoji: String,
    /// Fingerprints of the members who reacted.
    pub who: Vec<String>,
}

/// Glyph pictures drawn so far, the stickers others sent (parsed), and the user's own.
#[derive(Default)]
pub struct Art {
    images: HashMap<(u64, u8, u32), Image>,
    parsed: HashMap<u64, Option<Glyph>>,
    pub mine: Vec<UserSticker>,
    mine_dir: Option<PathBuf>,
}

fn source_key(source: &str) -> u64 {
    // From SHA-256, so one member cannot craft a sticker that takes another's cache slot.
    let d = freespeak_core::transfer::sha256_bytes(source.as_bytes());
    let mut k = [0u8; 8];
    k.copy_from_slice(&d[..8]);
    u64::from_le_bytes(k) | (1 << 63)
}

/// Stickers from other members kept parsed, and pictures kept drawn. Past these the caches
/// are emptied and refill from what is on screen.
const MAX_PARSED: usize = 256;
const MAX_IMAGES: usize = 4096;

/// Pixels for `points` at the window's `scale`.
fn pixels(points: f32, scale: f32) -> u32 {
    ((points * scale).round() as u32).clamp(8, art::MAX_RENDER_PX)
}

/// The glyph drawn at `px` pixels in `tone`, premultiplied for RemedyUI.
fn draw(glyph: &Glyph, px: u32, tone: u8) -> Image {
    let img = art::render(glyph, px, tone);
    let mut rgba = img.rgba;
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    Image::new(img.width, img.height, Arc::from(rgba))
}

impl Art {
    fn image(&mut self, key: (u64, u8, u32), glyph: &Glyph) -> Image {
        if let Some(i) = self.images.get(&key) {
            return i.clone();
        }
        if self.images.len() >= MAX_IMAGES {
            self.images.clear();
        }
        let img = draw(glyph, key.2, key.1);
        self.images.insert(key, img.clone());
        img
    }

    /// A built-in glyph, `points` on a side at `scale`.
    pub fn glyph(&mut self, index: usize, tone: u8, points: f32, scale: f32) -> Option<Image> {
        let glyph = art::builtin().get(index)?;
        let tone = if glyph.tones { tone.min(art::TONES - 1) } else { 0 };
        Some(self.image((index as u64, tone, pixels(points, scale)), glyph))
    }

    /// Picture and name for a sticker that arrived as source, or one of the user's own.
    pub fn source(&mut self, source: &str, points: f32, scale: f32) -> Option<(Image, String)> {
        let key = source_key(source);
        if self.parsed.len() >= MAX_PARSED && !self.parsed.contains_key(&key) {
            self.parsed.clear();
        }
        let glyph = self.parsed.entry(key).or_insert_with(|| art::builtin().parse_sticker(source).ok()).clone()?;
        let img = self.image((key, 0, pixels(points, scale)), &glyph);
        Some((img, glyph.name))
    }

    /// One of the user's own stickers.
    pub fn mine_image(&mut self, at: usize, points: f32, scale: f32) -> Option<Image> {
        let m = self.mine.get(at)?;
        let key = (source_key(&m.source), 0, pixels(points, scale));
        let glyph = m.glyph.clone();
        Some(self.image(key, &glyph))
    }
    /// Read the user's sticker folder the first time it is needed.
    pub fn ensure_loaded(&mut self, dir: &Path) {
        if self.mine_dir.is_none() {
            self.load_mine(dir);
        }
    }

    /// Read the user's sticker folder: one sticker per `.fsa` file.
    pub fn load_mine(&mut self, dir: &Path) {
        self.mine_dir = Some(dir.to_path_buf());
        self.mine.clear();
        let Ok(read) = std::fs::read_dir(dir) else { return };
        let mut paths: Vec<PathBuf> = read
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("fsa")))
            .collect();
        paths.sort();
        for path in paths.into_iter().take(MAX_MINE) {
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if meta.len() as usize > art::MAX_STICKER_SOURCE_BYTES {
                continue;
            }
            let Ok(source) = std::fs::read_to_string(&path) else { continue };
            if let Ok(glyph) = art::builtin().parse_sticker(&source) {
                if art::builtin().by_name(&glyph.name).is_none() && !self.mine.iter().any(|m| m.name == glyph.name) {
                    self.mine.push(UserSticker { name: glyph.name.clone(), source, glyph });
                }
            }
        }
    }

    /// Check a sticker source and keep it in the user's folder. Returns its name.
    pub fn keep(&mut self, source: &str) -> Result<String, String> {
        let dir = self.mine_dir.clone().ok_or(t("no sticker folder"))?;
        let glyph = art::builtin().parse_sticker(source).map_err(|e| e.to_string())?;
        if art::builtin().by_name(&glyph.name).is_some() {
            return Err(tf!("':{}:' is already a built-in name", glyph.name));
        }
        if self.mine.len() >= MAX_MINE && !self.mine.iter().any(|m| m.name == glyph.name) {
            return Err(t("your sticker folder is full").into());
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // The name was checked by the parser: a-z, 0-9 and _ only, so it is a safe file name.
        let path = dir.join(format!("{}.fsa", glyph.name));
        freespeak_core::storage::atomic_write(&path, source.as_bytes()).map_err(|e| e.to_string())?;
        let name = glyph.name.clone();
        self.load_mine(&dir);
        Ok(name)
    }

    pub fn import(&mut self, path: &Path) -> Result<String, String> {
        let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if meta.len() as usize > art::MAX_STICKER_SOURCE_BYTES {
            return Err(t("that sticker file is too large (8 KiB at most)").into());
        }
        let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        self.keep(&source)
    }

    pub fn remove_mine(&mut self, name: &str) {
        let Some(dir) = self.mine_dir.clone() else { return };
        if self.mine.iter().any(|m| m.name == name) {
            let _ = std::fs::remove_file(dir.join(format!("{name}.fsa")));
            self.load_mine(&dir);
        }
    }
}

/// True when the text has at least one glyph FreeSpeak can draw.
pub fn has_glyph(text: &str) -> bool {
    (text.contains(':') || !text.is_ascii())
        && art::builtin().segments(text).iter().any(|s| matches!(s, Seg::Glyph { .. }))
}

/// A line made only of emoji, or of one sticker, is shown large: its glyphs (index, tone)
/// and the size to show them at. `None` for an ordinary line.
pub fn solo(text: &str) -> Option<(Vec<(usize, u8)>, f32)> {
    if text.len() > 400 || !(text.contains(':') || !text.is_ascii()) {
        return None;
    }
    let lib = art::builtin();
    let segs = lib.segments(text);
    let points = match art::solo(lib, &segs) {
        art::Solo::No => return None,
        art::Solo::Emoji => JUMBO_POINTS,
        art::Solo::Sticker(_) => STICKER_POINTS,
    };
    let glyphs = segs
        .into_iter()
        .filter_map(|s| match s {
            Seg::Glyph { index, tone, .. } => Some((index, tone)),
            _ => None,
        })
        .collect();
    Some((glyphs, points))
}

/// Apply a reaction that arrived (or our own, echoed back).
pub fn apply_reaction(book: &mut HashMap<MessageId, Vec<Chip>>, id: MessageId, emoji: &str, fp: &str, add: bool) {
    if emoji.is_empty() || emoji.len() > MAX_REACTION_BYTES || emoji.chars().any(char::is_control) || fp.is_empty() {
        return;
    }
    if add {
        let chips = book.entry(id).or_default();
        match chips.iter().position(|c| c.emoji == emoji) {
            Some(at) => {
                if !chips[at].who.iter().any(|f| f == fp) {
                    chips[at].who.push(fp.to_string());
                }
            }
            None if chips.len() < MAX_REACTIONS => chips.push(Chip { emoji: emoji.to_string(), who: vec![fp.to_string()] }),
            None => {}
        }
    } else if let Some(chips) = book.get_mut(&id) {
        if let Some(chip) = chips.iter_mut().find(|c| c.emoji == emoji) {
            chip.who.retain(|f| f != fp);
        }
        chips.retain(|c| !c.who.is_empty());
        if chips.is_empty() {
            book.remove(&id);
        }
    }
}

/// The token a reaction or a message carries for a built-in glyph.
pub fn wire_token(index: usize, tone: u8) -> String {
    let lib = art::builtin();
    match lib.get(index) {
        Some(g) => lib.to_wire(&g.shortcode(), tone),
        None => String::new(),
    }
}

/// When the draft ends in `:xy`, the byte offset of that colon and the typed prefix.
pub fn completion_tail(draft: &str) -> Option<(usize, &str)> {
    let at = draft.rfind(':')?;
    let tail = &draft[at + 1..];
    if tail.len() < 2 || tail.len() > 32 || !tail.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return None;
    }
    if draft[..at].chars().next_back().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    Some((at, tail))
}


/// Remember a picked emoji, newest first.
pub fn note_recent(recent: &mut Vec<String>, name: &str) {
    recent.retain(|n| n != name);
    recent.insert(0, name.to_string());
    recent.truncate(MAX_RECENT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_add_remove_and_cap() {
        let mut book = HashMap::new();
        let id = [7u8; 16];
        apply_reaction(&mut book, id, ":gg:", "AA", true);
        apply_reaction(&mut book, id, ":gg:", "AA", true);
        apply_reaction(&mut book, id, ":gg:", "BB", true);
        assert_eq!(book[&id].len(), 1);
        assert_eq!(book[&id][0].who, vec!["AA".to_string(), "BB".to_string()]);
        apply_reaction(&mut book, id, ":gg:", "AA", false);
        assert_eq!(book[&id][0].who, vec!["BB".to_string()]);
        apply_reaction(&mut book, id, ":gg:", "BB", false);
        assert!(!book.contains_key(&id));

        // Junk never makes a chip, and a message holds a bounded number of them.
        apply_reaction(&mut book, id, "", "AA", true);
        apply_reaction(&mut book, id, "a\u{7}b", "AA", true);
        apply_reaction(&mut book, id, &"x".repeat(MAX_REACTION_BYTES + 1), "AA", true);
        apply_reaction(&mut book, id, ":gg:", "", true);
        assert!(!book.contains_key(&id));
        for i in 0..MAX_REACTIONS + 5 {
            apply_reaction(&mut book, id, &format!(":e{i}:"), "AA", true);
        }
        assert_eq!(book[&id].len(), MAX_REACTIONS);
        // Removing something that was never there leaves no empty chip behind.
        apply_reaction(&mut book, [1u8; 16], ":gg:", "AA", false);
        assert!(!book.contains_key(&[1u8; 16]));
    }

    #[test]
    fn completion_only_for_a_half_typed_name() {
        assert_eq!(completion_tail("gg :ro"), Some((3, "ro")));
        assert_eq!(completion_tail(":fire"), Some((0, "fire")));
        assert_eq!(completion_tail("at 12:30"), None);
        assert_eq!(completion_tail(":fire:"), None);
        assert_eq!(completion_tail("x :f"), None);
        assert_eq!(completion_tail("see http://ab"), None);
        assert_eq!(completion_tail(":Fire"), None);
    }

    #[test]
    fn recents_are_newest_first_without_repeats() {
        let mut recent = Vec::new();
        for n in ["a", "b", "a", "c"] {
            note_recent(&mut recent, n);
        }
        assert_eq!(recent, vec!["c", "a", "b"]);
        for i in 0..100 {
            note_recent(&mut recent, &format!("n{i}"));
        }
        assert_eq!(recent.len(), MAX_RECENT);
    }

    #[test]
    fn wire_tokens_and_glyph_detection() {
        let lib = art::builtin();
        let fire = lib.index_of("fire").unwrap();
        assert_eq!(wire_token(fire, 0), "\u{1F525}");
        let gg = lib.index_of("gg").unwrap();
        assert_eq!(wire_token(gg, 3), ":gg:");
        assert!(has_glyph("ok :gg:"));
        assert!(has_glyph("\u{1F525}"));
        assert!(!has_glyph("plain text, 12:30"));
    }

    #[test]
    fn the_sticker_folder_keeps_only_valid_stickers() {
        let dir = std::env::temp_dir().join(format!("fs-stickers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = "sticker my_cat | cat\n  fill #ffaa33\n  circle 32 34 22\n";
        std::fs::write(dir.join("my_cat.fsa"), good).unwrap();
        std::fs::write(dir.join("broken.fsa"), "sticker nope\n circle x\n").unwrap();
        std::fs::write(dir.join("clash.fsa"), "sticker good_game\n circle 32 32 9\n").unwrap();
        std::fs::write(dir.join("notes.txt"), good).unwrap();
        let mut cache = Art::default();
        cache.load_mine(&dir);
        assert_eq!(cache.mine.len(), 1);
        assert_eq!(cache.mine[0].name, "my_cat");
        // Keeping a sticker someone sent writes it under its own checked name.
        let other = "sticker their_dog\n  fill #3355ff\n  circle 32 32 20\n";
        assert_eq!(cache.keep(other).unwrap(), "their_dog");
        assert!(dir.join("their_dog.fsa").exists());
        assert!(cache.keep("sticker good_game\n circle 32 32 9\n").is_err());
        assert!(cache.keep("not a sticker").is_err());
        cache.remove_mine("their_dog");
        assert!(!dir.join("their_dog.fsa").exists());
        assert_eq!(cache.mine.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
