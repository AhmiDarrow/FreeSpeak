//! People's theme packages (docs/themes.md, docs/design/themes.md §3, §4, §7): a folder in
//! `<data>/themes/<id>/`, or one `.fstheme` file for import and for a space's host to send
//! its members.
//!
//! A package is data: a manifest (`theme.toml`), screens (`screens/*.rui`), scripts
//! (`scripts/*.lua`), art (pictures, sprite sheets, pixel art as text), fonts and sounds.
//! Nothing in it is run here; the interface builds the screens and runs the scripts in its
//! sandbox. This module only decides whether a package is well formed and within its limits,
//! and gives it one canonical form whose SHA-256 names it.
//!
//! The single-file form is a strict container of FreeSpeak's own, not an archive format:
//!
//! ```text
//! "FSTHEME1"                       8 bytes
//! entry count                      u32, little-endian
//! per entry, sorted by path:       u16 path length, path (UTF-8), u32 size, the bytes
//! ```
//!
//! No compression (so no decompression bombs), no directories, links, permissions or
//! timestamps, paths in one spelling (lower-case ASCII, `/` between parts, nothing that
//! climbs), entries strictly in order (so no duplicates, and one package has exactly one
//! encoding), nothing after the last entry. A package's content hash is the SHA-256 of that
//! encoding.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use crate::error::{Error, Result};

/// The container's first bytes.
pub const MAGIC: &[u8; 8] = b"FSTHEME1";
/// The theme API this FreeSpeak speaks (the bindings and elements in docs/themes.md).
/// A package asking for a newer one is refused with a plain reason.
pub const API_VERSION: u32 = 1;
/// The largest package, in bytes (the plan's download cap).
pub const MAX_PACKAGE_BYTES: u64 = crate::transfer::MAX_THEME_BYTES;
/// The most files in one package.
pub const MAX_FILES: usize = 512;
/// The longest path inside a package, in bytes.
pub const MAX_PATH_BYTES: usize = 120;
/// The deepest path (`art/rooms/fire.png` is three parts).
pub const MAX_PATH_PARTS: usize = 4;
/// Text files: the manifest, screens, scripts, skins, pixel art and sprite sheets.
pub const MAX_TEXT_BYTES: usize = 512 * 1024;
/// One picture.
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// One font.
pub const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
/// One sound.
pub const MAX_SOUND_BYTES: usize = 4 * 1024 * 1024;
/// A picture's widest or tallest side, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// A picture's pixels (so a small file cannot claim a huge canvas).
pub const MAX_IMAGE_PIXELS: u64 = 16 * 1024 * 1024;
/// The longest event sound, in seconds.
pub const MAX_SOUND_SECONDS: u32 = 3;
/// Screens a package may draw.
pub const SCREENS: &[&str] = &["session", "narrow"];
/// FreeSpeak's events a package may give its own sound.
pub const SOUND_EVENTS: &[&str] = &["join", "leave", "message", "mention", "mute", "unmute"];

/// What kind of file a path is, by its folder and extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Manifest,
    Skin,
    Screen,
    Script,
    Image,
    Svg,
    PixelArt,
    Sheet,
    Font,
    Wav,
    Ogg,
    /// README or LICENSE text, shown to people choosing the theme.
    Note,
    /// An effect graph (`effects/*.rfx`, RemedyUI's effects syntax). Reserved: accepted,
    /// checked as text within its limit, not run by this version.
    Effect,
}

impl FileKind {
    fn cap(self) -> usize {
        match self {
            FileKind::Image | FileKind::Svg => MAX_IMAGE_BYTES,
            FileKind::Font => MAX_FONT_BYTES,
            FileKind::Wav | FileKind::Ogg => MAX_SOUND_BYTES,
            FileKind::Note => 64 * 1024,
            _ => MAX_TEXT_BYTES,
        }
    }

    fn text(self) -> bool {
        matches!(
            self,
            FileKind::Manifest
                | FileKind::Skin
                | FileKind::Screen
                | FileKind::Script
                | FileKind::PixelArt
                | FileKind::Sheet
                | FileKind::Note
                | FileKind::Svg
                | FileKind::Effect
        )
    }
}

fn bad(msg: impl Into<String>) -> Error {
    Error::protocol(msg.into())
}

/// The kind of the file at `path`, or why such a path is not allowed in a package.
pub fn check_path(path: &str) -> Result<FileKind> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return Err(bad(format!("the path {path:?} is empty or longer than {MAX_PATH_BYTES} bytes")));
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_PATH_PARTS {
        return Err(bad(format!("{path}: folders nest at most {} deep", MAX_PATH_PARTS - 1)));
    }
    for p in &parts {
        let ok_char = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' || c == '.';
        if p.is_empty() || p.starts_with('.') || p.ends_with('.') || p.contains("..") || !p.chars().all(ok_char) {
            return Err(bad(format!(
                "{path}: each part of a path is lower-case letters, digits, '-', '_' and '.' (not first or last)"
            )));
        }
    }
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let folder = if parts.len() > 1 { parts[0] } else { "" };
    let kind = match (folder, ext) {
        ("", _) if path == "theme.toml" => FileKind::Manifest,
        ("", _) if path == "skin.fskin" => FileKind::Skin,
        ("", "md" | "txt") if path.starts_with("readme") || path.starts_with("license") => FileKind::Note,
        ("screens", "rui") => FileKind::Screen,
        ("scripts", "lua") => FileKind::Script,
        ("art", "png" | "jpg" | "jpeg" | "webp" | "gif") => FileKind::Image,
        ("art", "svg") => FileKind::Svg,
        ("art", "pixel") => FileKind::PixelArt,
        ("art", "sheet") => FileKind::Sheet,
        ("fonts", "ttf" | "otf") => FileKind::Font,
        ("sounds", "wav") => FileKind::Wav,
        ("sounds", "ogg") => FileKind::Ogg,
        ("effects", "rfx") => FileKind::Effect,
        _ => {
            return Err(bad(format!(
                "{path}: not a file a theme may hold (theme.toml, skin.fskin, readme/license, screens/*.rui, scripts/*.lua, \
                 art/*.png|jpg|webp|gif|svg|pixel|sheet, fonts/*.ttf|otf, sounds/*.wav|ogg, effects/*.rfx)"
            )))
        }
    };
    if kind == FileKind::Screen {
        let stem = parts[parts.len() - 1].trim_end_matches(".rui");
        if parts.len() != 2 || !SCREENS.contains(&stem) {
            return Err(bad(format!("{path}: a screen is screens/<name>.rui, name one of {SCREENS:?}")));
        }
    }
    Ok(kind)
}

/// A theme's manifest (`theme.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Lower-case letters, digits, `-` and `_`; at most 48.
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    /// The theme API it was written for.
    pub api: u32,
    pub description: String,
    pub license: String,
    /// The font family its text uses (one of its fonts, or one the system has); the person's
    /// own font choice still comes first.
    pub font: String,
    /// It takes the person's skin; otherwise its own `skin.fskin` (or the default look).
    pub accepts_skins: bool,
    /// The screens it draws ("session" always; "narrow" for phones).
    pub screens: Vec<String>,
    /// Its own sounds for FreeSpeak's events: event to a `sounds/*.wav` path or notes
    /// (`"523@0+90 784@80+140"`: hertz at milliseconds plus length).
    pub sounds: BTreeMap<String, String>,
    /// Art a space's host may give each room (`house = "Tree house"`): id to what it is called.
    pub room_art: BTreeMap<String, String>,
}

/// One value in the manifest's small TOML.
#[derive(Clone, Debug, PartialEq)]
enum Tv {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
}

fn unquote(raw: &str, line: usize) -> Result<(String, usize)> {
    // `raw` starts at the opening quote; returns the text and the bytes used.
    let mut out = String::new();
    let mut chars = raw.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, i + 1)),
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                _ => return Err(bad(format!("theme.toml:{line}: unknown escape in text"))),
            },
            c if c.is_control() => return Err(bad(format!("theme.toml:{line}: a control character in text"))),
            c => out.push(c),
        }
    }
    Err(bad(format!("theme.toml:{line}: text is not closed with \"")))
}

fn parse_value(raw: &str, line: usize) -> Result<Tv> {
    let raw = raw.trim();
    let rest_ok = |rest: &str| {
        let r = rest.trim();
        r.is_empty() || r.starts_with('#')
    };
    if raw.starts_with('"') {
        let (s, used) = unquote(raw, line)?;
        if !rest_ok(&raw[used..]) {
            return Err(bad(format!("theme.toml:{line}: something after the text")));
        }
        return Ok(Tv::Str(s));
    }
    if let Some(mut rest) = raw.strip_prefix('[') {
        let mut items = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(']') {
                if !rest_ok(after) {
                    return Err(bad(format!("theme.toml:{line}: something after the list")));
                }
                return Ok(Tv::List(items));
            }
            if !rest.starts_with('"') {
                return Err(bad(format!("theme.toml:{line}: a list holds text in quotes, on one line")));
            }
            let (s, used) = unquote(rest, line)?;
            items.push(s);
            if items.len() > 64 {
                return Err(bad(format!("theme.toml:{line}: the list is too long")));
            }
            rest = rest[used..].trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest);
        }
    }
    let word = raw.split('#').next().unwrap_or("").trim();
    match word {
        "true" => Ok(Tv::Bool(true)),
        "false" => Ok(Tv::Bool(false)),
        w => w.parse::<i64>().map(Tv::Int).map_err(|_| bad(format!("theme.toml:{line}: {w:?} is not text, a number, true or false"))),
    }
}

fn ident(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Text a person reads: one line, no control characters, at most `max` characters.
fn plain(s: &str, max: usize, what: &str) -> Result<String> {
    if s.chars().count() > max || s.chars().any(|c| c.is_control() || is_bidi_control(c)) {
        return Err(bad(format!("theme.toml: {what} is one line of at most {max} characters")));
    }
    Ok(s.trim().to_owned())
}

/// Characters that reorder or hide text on screen (so a name could show as something else):
/// direction controls, zero-width characters, line and paragraph separators.
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200B}'..='\u{200F}'
            | '\u{061C}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}'
            | '\u{00AD}'
            | '\u{034F}'
    )
}

/// Pictures in one package, decoded, at most (a package of many large pictures would otherwise
/// pass each picture's own limit and still fill memory).
pub const MAX_PACKAGE_PIXELS: u64 = 64 * 1024 * 1024;

impl Manifest {
    /// Reads `theme.toml`. Errors say the line.
    pub fn parse(text: &str) -> Result<Manifest> {
        let mut top: BTreeMap<String, (Tv, usize)> = BTreeMap::new();
        let mut m = Manifest { accepts_skins: true, ..Manifest::default() };
        let mut section = String::new();
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let l = raw.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if let Some(name) = l.strip_prefix('[') {
                let name = name.split('#').next().unwrap_or("").trim().strip_suffix(']').map(str::trim);
                match name {
                    Some(n @ ("sounds" | "room_art")) => section = n.to_owned(),
                    _ => return Err(bad(format!("theme.toml:{line}: sections are [sounds] and [room_art]"))),
                }
                continue;
            }
            let Some((k, v)) = l.split_once('=') else {
                return Err(bad(format!("theme.toml:{line}: expected key = value")));
            };
            let k = k.trim();
            if !ident(k, 48) {
                return Err(bad(format!("theme.toml:{line}: {k:?} is not a key")));
            }
            let v = parse_value(v, line)?;
            match section.as_str() {
                "" => {
                    if top.insert(k.to_owned(), (v, line)).is_some() {
                        return Err(bad(format!("theme.toml:{line}: {k} is given twice")));
                    }
                }
                "sounds" => {
                    if !SOUND_EVENTS.contains(&k) {
                        return Err(bad(format!("theme.toml:{line}: no event {k:?}; events are {SOUND_EVENTS:?}")));
                    }
                    let Tv::Str(s) = v else { return Err(bad(format!("theme.toml:{line}: a sound is a path or notes, in quotes"))) };
                    if m.sounds.insert(k.to_owned(), s).is_some() {
                        return Err(bad(format!("theme.toml:{line}: {k} is given twice")));
                    }
                }
                _ => {
                    let Tv::Str(s) = v else { return Err(bad(format!("theme.toml:{line}: node art is named in quotes"))) };
                    if m.room_art.len() >= 64 {
                        return Err(bad(format!("theme.toml:{line}: at most 64 kinds of node art")));
                    }
                    if m.room_art.insert(k.to_owned(), plain(&s, 48, "a node art's name")?).is_some() {
                        return Err(bad(format!("theme.toml:{line}: {k} is given twice")));
                    }
                }
            }
        }
        let take_str = |top: &mut BTreeMap<String, (Tv, usize)>, k: &str| -> Result<Option<String>> {
            match top.remove(k) {
                None => Ok(None),
                Some((Tv::Str(s), _)) => Ok(Some(s)),
                Some((_, line)) => Err(bad(format!("theme.toml:{line}: {k} is text, in quotes"))),
            }
        };
        m.id = take_str(&mut top, "id")?.ok_or_else(|| bad("theme.toml: id is missing"))?;
        if !ident(&m.id, 48) {
            return Err(bad("theme.toml: id is 1 to 48 lower-case letters, digits, '-' or '_'"));
        }
        m.name = plain(&take_str(&mut top, "name")?.ok_or_else(|| bad("theme.toml: name is missing"))?, 48, "name")?;
        if m.name.is_empty() {
            return Err(bad("theme.toml: name is empty"));
        }
        m.author = plain(&take_str(&mut top, "author")?.unwrap_or_default(), 64, "author")?;
        m.version = plain(&take_str(&mut top, "version")?.unwrap_or_else(|| "1".into()), 32, "version")?;
        m.description = plain(&take_str(&mut top, "description")?.unwrap_or_default(), 280, "description")?;
        m.license = plain(&take_str(&mut top, "license")?.unwrap_or_default(), 64, "license")?;
        m.font = plain(&take_str(&mut top, "font")?.unwrap_or_default(), 64, "font")?;
        m.api = match top.remove("api") {
            Some((Tv::Int(n), _)) if n >= 1 => u32::try_from(n).unwrap_or(u32::MAX),
            Some((_, line)) => return Err(bad(format!("theme.toml:{line}: api is a whole number from 1"))),
            None => return Err(bad("theme.toml: api is missing (this FreeSpeak speaks api = 1)")),
        };
        if m.api > API_VERSION {
            return Err(bad(format!(
                "this theme needs theme API {}; this FreeSpeak has {API_VERSION}. Updating FreeSpeak may bring it.",
                m.api
            )));
        }
        m.accepts_skins = match top.remove("accepts_skins") {
            None => true,
            Some((Tv::Bool(b), _)) => b,
            Some((_, line)) => return Err(bad(format!("theme.toml:{line}: accepts_skins is true or false"))),
        };
        m.screens = match top.remove("screens") {
            None => vec!["session".into()],
            Some((Tv::List(l), line)) => {
                for s in &l {
                    if !SCREENS.contains(&s.as_str()) {
                        return Err(bad(format!("theme.toml:{line}: no screen {s:?}; screens are {SCREENS:?}")));
                    }
                }
                l
            }
            Some((_, line)) => return Err(bad(format!("theme.toml:{line}: screens is a list, like [\"session\"]"))),
        };
        if !m.screens.iter().any(|s| s == "session") {
            return Err(bad("theme.toml: screens must include \"session\""));
        }
        m.screens.sort();
        m.screens.dedup();
        if let Some((k, (_, line))) = top.into_iter().next() {
            return Err(bad(format!("theme.toml:{line}: unknown key {k:?}")));
        }
        Ok(m)
    }
}

/// A sound for an event: a short recording, or notes made the way FreeSpeak's own are.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// 48 kHz mono samples.
    Pcm(Vec<i16>),
    /// Notes: hertz, start in ms, length in ms.
    Notes(Vec<(f32, u32, u32)>),
}

/// Parses notes: `"523@0+90 784@80+140"`.
pub fn parse_notes(s: &str) -> Result<Vec<(f32, u32, u32)>> {
    let mut out = Vec::new();
    for part in s.split_whitespace() {
        let err = || bad(format!("notes are hertz@start+length in ms, like 523@0+90 (not {part:?})"));
        let (hz, rest) = part.split_once('@').ok_or_else(err)?;
        let (at, len) = rest.split_once('+').ok_or_else(err)?;
        let hz: f32 = hz.parse().map_err(|_| err())?;
        let (at, len): (u32, u32) = (at.parse().map_err(|_| err())?, len.parse().map_err(|_| err())?);
        // Checked: a huge length must not wrap past the limit (red team, November 2026).
        let end = at.saturating_add(len);
        if !(20.0..=12_000.0).contains(&hz) || end > MAX_SOUND_SECONDS * 1000 || len == 0 {
            return Err(bad(format!("{part}: notes are 20 to 12000 Hz and end within {MAX_SOUND_SECONDS} s")));
        }
        out.push((hz, at, len));
        if out.len() > 32 {
            return Err(bad("at most 32 notes in one sound"));
        }
    }
    if out.is_empty() {
        return Err(bad("a sound has no notes"));
    }
    Ok(out)
}

/// Reads a WAV recording (PCM, 8 or 16 bit, mono or stereo, 8 to 96 kHz, at most
/// [`MAX_SOUND_SECONDS`]) as 48 kHz mono.
pub fn decode_wav(bytes: &[u8]) -> Result<Vec<i16>> {
    let err = |m: &str| bad(format!("a .wav sound: {m}"));
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(err("not a RIFF WAVE file"));
    }
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (mut fmt, mut data) = (None, None);
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32_at(bytes, at + 4) as usize;
        let start = at + 8;
        let end = start.checked_add(len).filter(|e| *e <= bytes.len()).ok_or_else(|| err("a chunk runs past the end"))?;
        match id {
            b"fmt " if len >= 16 => fmt = Some(&bytes[start..end]),
            b"data" => data = Some(&bytes[start..end]),
            _ => {}
        }
        at = end + (len & 1);
    }
    let (fmt, data) = (fmt.ok_or_else(|| err("no format"))?, data.ok_or_else(|| err("no samples"))?);
    let (format, channels, rate, bits) = (u16_at(fmt, 0), u16_at(fmt, 2), u32_at(fmt, 4), u16_at(fmt, 14));
    if format != 1 || !(1..=2).contains(&channels) || !(8000..=96_000).contains(&rate) || !(bits == 8 || bits == 16) {
        return Err(err("only PCM, 8 or 16 bit, mono or stereo, 8 to 96 kHz"));
    }
    let frame = usize::from(channels) * usize::from(bits / 8);
    let frames = data.len() / frame;
    if frames as u64 > u64::from(rate) * u64::from(MAX_SOUND_SECONDS) {
        return Err(err(&format!("longer than {MAX_SOUND_SECONDS} seconds")));
    }
    let sample = |f: usize, c: usize| -> f32 {
        let i = f * frame + c * usize::from(bits / 8);
        if bits == 8 {
            (f32::from(data[i]) - 128.0) / 128.0
        } else {
            f32::from(i16::from_le_bytes([data[i], data[i + 1]])) / 32768.0
        }
    };
    let out_len = (frames as u64 * 48_000 / u64::from(rate)) as usize;
    let mut out = Vec::with_capacity(out_len);
    for o in 0..out_len {
        let f = ((o as u64 * u64::from(rate)) / 48_000) as usize;
        let f = f.min(frames.saturating_sub(1));
        let v: f32 = (0..usize::from(channels)).map(|c| sample(f, c)).sum::<f32>() / f32::from(channels);
        out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
    Ok(out)
}

/// Pixel art written as text (`art/<name>.pixel`):
///
/// ```text
/// -- comments start with two dashes, on a line of their own
/// palette
/// . clear
/// r #d04020
/// -- a theme colour role: bg, panel, text, muted, accent, ok, warn, alarm, border
/// a accent
/// -- a state, and its frames per second (0: still)
/// state idle 0
/// .rr.
/// rrrr
/// -- the next frame of this state
/// frame
/// .aa.
/// aaaa
/// state speaking 6
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct PixelText {
    /// Character to colour: `#rrggbb[aa]`, a theme role, or `clear`.
    pub palette: Vec<(char, String)>,
    /// States in order: name, frames per second, frames (rows of characters).
    pub states: Vec<(String, f32, Vec<Vec<String>>)>,
}

/// Theme colour roles pixel art and lines may name.
pub const INK_ROLES: &[&str] = &["bg", "panel", "text", "muted", "accent", "ok", "warn", "alarm", "border", "accent_text"];

fn ink_ok(s: &str) -> bool {
    s == "clear" || INK_ROLES.contains(&s) || crate::skins::Color::parse(s).is_ok()
}

/// The biggest pixel-art frame side and frames per state.
const MAX_PIXEL_SIDE: usize = 256;
const MAX_FRAMES: usize = 64;

/// Reads pixel art; errors say the file and line.
pub fn parse_pixel(file: &str, text: &str) -> Result<PixelText> {
    let mut p = PixelText { palette: Vec::new(), states: Vec::new() };
    let mut in_palette = false;
    let mut width = None;
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let e = |m: &str| bad(format!("{file}:{line}: {m}"));
        let t = raw.trim();
        if t.is_empty() || t.starts_with("--") {
            continue;
        }
        let mut words = t.split_whitespace();
        match words.next() {
            Some("palette") if words.next().is_none() => in_palette = true,
            Some("state") => {
                in_palette = false;
                let name = words.next().filter(|n| ident(n, 32)).ok_or_else(|| e("state <name> [fps]"))?;
                let fps: f32 = words.next().map_or(Ok(0.0), str::parse).map_err(|_| e("fps is a number"))?;
                if !(0.0..=30.0).contains(&fps) {
                    return Err(e("fps is 0 to 30"));
                }
                if p.states.iter().any(|s| s.0 == name) {
                    return Err(e("that state is given twice"));
                }
                if p.states.len() >= 16 {
                    return Err(e("at most 16 states"));
                }
                p.states.push((name.to_owned(), fps, vec![Vec::new()]));
            }
            Some("frame") if words.next().is_none() => {
                let st = p.states.last_mut().ok_or_else(|| e("a frame belongs to a state"))?;
                if st.2.len() >= MAX_FRAMES {
                    return Err(e("too many frames"));
                }
                st.2.push(Vec::new());
            }
            _ if in_palette => {
                let mut cs = t.chars();
                let (Some(c), Some(' ')) = (cs.next(), cs.next()) else { return Err(e("a palette line is <character> <colour>")) };
                let ink = cs.as_str().trim();
                if !ink_ok(ink) {
                    return Err(e("a colour is #rrggbb, #rrggbbaa, clear or a theme role"));
                }
                if c.is_whitespace() || p.palette.iter().any(|(x, _)| *x == c) || p.palette.len() >= 64 {
                    return Err(e("a palette character is given twice, or the palette has more than 64"));
                }
                p.palette.push((c, ink.to_owned()));
            }
            _ => {
                let st = p.states.last_mut().ok_or_else(|| e("rows belong to a state (state <name>)"))?;
                let row = t.to_owned();
                if row.chars().any(|c| !p.palette.iter().any(|(x, _)| *x == c)) {
                    return Err(e("a character in this row is not in the palette"));
                }
                let n = row.chars().count();
                if *width.get_or_insert(n) != n || n > MAX_PIXEL_SIDE {
                    return Err(e("every row is as wide as the first, at most 256"));
                }
                let frame = st.2.last_mut().ok_or_else(|| e("no frame"))?;
                if frame.len() >= MAX_PIXEL_SIDE {
                    return Err(e("at most 256 rows"));
                }
                frame.push(row);
            }
        }
    }
    if p.states.is_empty() {
        return Err(bad(format!("{file}: pixel art has no state")));
    }
    let height = p.states[0].2[0].len();
    for (name, _, frames) in &p.states {
        if frames.iter().any(|f| f.is_empty() || f.len() != height) {
            return Err(bad(format!("{file}: every frame of {name} is as tall as the first")));
        }
    }
    Ok(p)
}

/// A sprite sheet (`art/<name>.sheet`): a picture cut into cells, with states as runs of cells.
///
/// ```text
/// image = art/fire.png
/// cell = 16x16
/// state idle = 0,1,2,3 @ 6     # cells, at frames per second
/// state out = 4
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SheetText {
    pub image: String,
    pub cell: (u32, u32),
    pub states: Vec<(String, Vec<u32>, f32)>,
}

/// Reads a sprite sheet; errors say the file and line.
pub fn parse_sheet(file: &str, text: &str) -> Result<SheetText> {
    let (mut image, mut cell, mut states) = (None, None, Vec::new());
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let e = |m: &str| bad(format!("{file}:{line}: {m}"));
        let t = raw.split('#').next().unwrap_or("").trim();
        if t.is_empty() {
            continue;
        }
        let (k, v) = t.split_once('=').ok_or_else(|| e("expected key = value"))?;
        let (k, v) = (k.trim(), v.trim());
        if k == "image" {
            if check_path(v)? != FileKind::Image {
                return Err(e("image is a picture in art/"));
            }
            image = Some(v.to_owned());
        } else if k == "cell" {
            let (w, h) = v.split_once('x').ok_or_else(|| e("cell is <width>x<height>"))?;
            let (w, h): (u32, u32) = (w.trim().parse().map_err(|_| e("cell width"))?, h.trim().parse().map_err(|_| e("cell height"))?);
            if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
                return Err(e("a cell is 1 to 1024 pixels a side"));
            }
            cell = Some((w, h));
        } else if let Some(name) = k.strip_prefix("state ") {
            let name = name.trim();
            if !ident(name, 32) || states.iter().any(|(n, _, _): &(String, _, _)| n == name) || states.len() >= 16 {
                return Err(e("a state's name is a short id, given once, at most 16 states"));
            }
            let (cells, fps) = match v.split_once('@') {
                Some((c, f)) => (c, f.trim().parse::<f32>().map_err(|_| e("fps is a number"))?),
                None => (v, 0.0),
            };
            if !(0.0..=30.0).contains(&fps) {
                return Err(e("fps is 0 to 30"));
            }
            let cells: Vec<u32> = cells.split(',').map(|c| c.trim().parse()).collect::<std::result::Result<_, _>>().map_err(|_| e("cells are numbers"))?;
            if cells.is_empty() || cells.len() > MAX_FRAMES || cells.iter().any(|c| *c >= 4096) {
                return Err(e("1 to 64 cells, each under 4096"));
            }
            states.push((name.to_owned(), cells, fps));
        } else {
            return Err(e("keys are image, cell and state <name>"));
        }
    }
    let image = image.ok_or_else(|| bad(format!("{file}: image is missing")))?;
    let cell = cell.ok_or_else(|| bad(format!("{file}: cell is missing")))?;
    if states.is_empty() {
        return Err(bad(format!("{file}: a sheet has no state")));
    }
    Ok(SheetText { image, cell, states })
}

/// Checks an SVG's tags and attributes, not its text: nothing in it may run, load or point
/// outside the picture. A namespace prefix (`svg:script`) counts as the bare name.
pub fn check_svg(t: &str) -> std::result::Result<(), String> {
    const TAGS: &[&str] = &["script", "foreignobject", "image", "feimage", "iframe", "object", "embed", "audio", "video", "animate", "set", "animatemotion", "animatetransform", "handler", "listener", "a"];
    let lower = t.to_ascii_lowercase();
    if lower.contains("javascript:") || lower.contains("@import") {
        return Err("a script or an import".into());
    }
    // A CSS escape could spell url( or @import another way (`u\72l(`).
    if lower.contains('\\') {
        return Err("a backslash (CSS escape)".into());
    }
    // A character reference spells anything (`&#x75;rl(`, `&#64;import`) once the XML is read:
    // only the five built-in entities, which spell none of the words checked here.
    for (at, _) in lower.match_indices('&') {
        if !["amp;", "lt;", "gt;", "quot;", "apos;"].iter().any(|e| lower[at + 1..].starts_with(e)) {
            return Err("a character reference or entity".into());
        }
    }
    let lead = lower.len() - lower.trim_start().len();
    let mut i = 0;
    while let Some(off) = lower[i..].find('<') {
        let start = i + off + 1;
        let rest = &lower[start..];
        if rest.starts_with("!--") {
            i = start + rest.find("-->").map_or(rest.len(), |e| e + 3);
            continue;
        }
        if rest.starts_with("![cdata[") {
            i = start + rest.find("]]>").map_or(rest.len(), |e| e + 3);
            continue;
        }
        if rest.starts_with('!') {
            return Err("a declaration".into());
        }
        // Only the XML declaration, and only first.
        if rest.starts_with('?') && !(rest.starts_with("?xml ") && i + off == lead) {
            return Err("a processing instruction".into());
        }
        let end = start + rest.find('>').ok_or("a tag left open")?;
        let tag = &lower[start..end];
        let name_end = tag.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(tag.len());
        let name = tag[..name_end].trim_start_matches('/');
        let local = name.rsplit(':').next().unwrap_or(name);
        if TAGS.contains(&local) {
            return Err(format!("the element {local}"));
        }
        // Attributes: name="value" or name='value'.
        let mut a = &tag[name_end..];
        while let Some(eq) = a.find('=') {
            let attr = a[..eq].trim().rsplit(|c: char| c.is_ascii_whitespace()).next().unwrap_or("");
            let after = a[eq + 1..].trim_start();
            let (value, next) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let close = after[1..].find(q).ok_or("an attribute left open")?;
                    (&after[1..1 + close], &after[close + 2..])
                }
                _ => {
                    let e = after.find(|c: char| c.is_ascii_whitespace()).unwrap_or(after.len());
                    (&after[..e], &after[e..])
                }
            };
            // Other namespaces (`ev:event`) carry behaviour this list does not know.
            if attr.split_once(':').is_some_and(|(p, _)| !matches!(p, "xlink" | "xml" | "xmlns")) {
                return Err(format!("the attribute {attr}"));
            }
            let local = attr.rsplit(':').next().unwrap_or(attr);
            if local.starts_with("on") {
                return Err(format!("the handler {attr}"));
            }
            if (local == "href" || local == "src") && !value.trim_start().starts_with('#') {
                return Err(format!("a link in {attr}"));
            }
            a = next;
        }
        i = end + 1;
    }
    // Styles: a url() in a style element or attribute points only inside the picture.
    for u in lower.split("url(").skip(1) {
        if !u.trim_start_matches(['"', '\'', ' ']).starts_with('#') {
            return Err("a url() outside the picture".into());
        }
    }
    Ok(())
}

/// The size of a picture, read from its header only (nothing is decoded).
pub fn image_size(bytes: &[u8]) -> Result<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| bad(format!("picture: {e}")))?
        .into_dimensions()
        .map_err(|e| bad(format!("picture: {e}")))
}

/// A checked theme package: its manifest, its files, its canonical encoding's hash.
#[derive(Clone, Debug)]
pub struct Package {
    pub manifest: Manifest,
    files: BTreeMap<String, Arc<[u8]>>,
    sha256: [u8; 32],
    size: u64,
}

impl Package {
    /// Checks `files` (path to bytes) as a package.
    pub fn from_files(files: BTreeMap<String, Vec<u8>>) -> Result<Package> {
        if files.len() > MAX_FILES {
            return Err(bad(format!("a theme holds at most {MAX_FILES} files")));
        }
        let mut total = 0u64;
        let mut kinds = BTreeMap::new();
        for (path, bytes) in &files {
            let kind = check_path(path)?;
            if bytes.len() > kind.cap() {
                return Err(bad(format!("{path} is {} bytes; the most for that kind of file is {}", bytes.len(), kind.cap())));
            }
            if kind.text() {
                let text = std::str::from_utf8(bytes).map_err(|_| bad(format!("{path} is not UTF-8 text")))?;
                if text.contains('\0') {
                    return Err(bad(format!("{path} holds a NUL character")));
                }
            }
            total += bytes.len() as u64;
            kinds.insert(path.clone(), kind);
        }
        if total > MAX_PACKAGE_BYTES {
            return Err(bad(format!("the theme is {total} bytes; the most is {MAX_PACKAGE_BYTES}")));
        }
        let text = |p: &str| files.get(p).and_then(|b| std::str::from_utf8(b).ok());
        let manifest = Manifest::parse(text("theme.toml").ok_or_else(|| bad("theme.toml is missing"))?)?;
        for s in &manifest.screens {
            if !files.contains_key(&format!("screens/{s}.rui")) {
                return Err(bad(format!("theme.toml names the screen {s:?} but screens/{s}.rui is missing")));
            }
        }
        let mut pixels = 0u64;
        for (path, kind) in &kinds {
            let bytes = &files[path];
            match kind {
                FileKind::Image => {
                    let (w, h) = image_size(bytes).map_err(|e| bad(format!("{path}: {e}")))?;
                    if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
                        return Err(bad(format!("{path} is {w}x{h}; pictures are at most {MAX_IMAGE_SIDE} a side")));
                    }
                    pixels += u64::from(w) * u64::from(h);
                    if pixels > MAX_PACKAGE_PIXELS {
                        return Err(bad(format!("the theme's pictures hold more than {MAX_PACKAGE_PIXELS} pixels in all")));
                    }
                }
                FileKind::Svg => {
                    let t = text(path).ok_or_else(|| bad(format!("{path}: an SVG is UTF-8 text")))?;
                    check_svg(t).map_err(|e| bad(format!("{path}: an SVG in a theme has no scripts, entities, foreign objects or links outside itself ({e})")))?;
                }
                FileKind::PixelArt => {
                    parse_pixel(path, text(path).unwrap_or(""))?;
                }
                FileKind::Sheet => {
                    let s = parse_sheet(path, text(path).unwrap_or(""))?;
                    let img = files.get(&s.image).ok_or_else(|| bad(format!("{path}: {} is not in the theme", s.image)))?;
                    let (w, h) = image_size(img)?;
                    let cells = (w / s.cell.0) * (h / s.cell.1);
                    if let Some((n, _, _)) = s.states.iter().find(|(_, c, _)| c.iter().any(|c| *c >= cells)) {
                        return Err(bad(format!("{path}: state {n} names a cell past the {cells} in the picture")));
                    }
                }
                FileKind::Wav => {
                    decode_wav(bytes).map_err(|e| bad(format!("{path}: {e}")))?;
                }
                FileKind::Skin => {
                    crate::skins::parse(text(path).unwrap_or("")).map_err(|e| bad(format!("skin.fskin: {e}")))?;
                }
                _ => {}
            }
        }
        for (event, s) in &manifest.sounds {
            if s.starts_with("sounds/") {
                match kinds.get(s) {
                    Some(FileKind::Wav | FileKind::Ogg) => {}
                    _ => return Err(bad(format!("theme.toml: the {event} sound {s} is not in the theme"))),
                }
            } else {
                parse_notes(s).map_err(|e| bad(format!("theme.toml: the {event} sound: {e}")))?;
            }
        }
        let files: BTreeMap<String, Arc<[u8]>> = files.into_iter().map(|(k, v)| (k, Arc::from(v))).collect();
        let mut p = Package { manifest, files, sha256: [0; 32], size: 0 };
        let bytes = p.to_bytes();
        p.size = bytes.len() as u64;
        p.sha256 = crate::transfer::sha256_bytes(&bytes);
        Ok(p)
    }

    /// Reads the single-file form, strictly (see the module docs).
    pub fn from_bytes(bytes: &[u8]) -> Result<Package> {
        if bytes.len() as u64 > MAX_PACKAGE_BYTES + 64 * 1024 {
            return Err(bad("the theme file is larger than a theme may be"));
        }
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8]> {
            let end = at.checked_add(n).filter(|e| *e <= bytes.len()).ok_or_else(|| bad("the theme file is cut short"))?;
            let s = &bytes[at..end];
            at = end;
            Ok(s)
        };
        if take(8)? != MAGIC {
            return Err(bad("not a FreeSpeak theme file"));
        }
        let count = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("count"))?) as usize;
        if count > MAX_FILES {
            return Err(bad(format!("a theme holds at most {MAX_FILES} files")));
        }
        let mut files = BTreeMap::new();
        let mut last: Option<String> = None;
        for _ in 0..count {
            let n = u16::from_le_bytes(take(2)?.try_into().map_err(|_| bad("path"))?) as usize;
            let path = std::str::from_utf8(take(n)?).map_err(|_| bad("a path is not UTF-8"))?.to_owned();
            let kind = check_path(&path)?;
            if last.as_ref().is_some_and(|l| l.as_str() >= path.as_str()) {
                return Err(bad("the theme file's entries are out of order or repeated"));
            }
            let len = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("size"))?) as usize;
            // Checked before the bytes are taken, so a lying size costs nothing.
            if len > kind.cap() {
                return Err(bad(format!("{path} is larger than that kind of file may be")));
            }
            files.insert(path.clone(), take(len)?.to_vec());
            last = Some(path);
        }
        if at != bytes.len() {
            return Err(bad("the theme file has bytes after its last entry"));
        }
        let p = Package::from_files(files)?;
        debug_assert_eq!(p.size, bytes.len() as u64, "a strictly read file is canonical");
        Ok(p)
    }

    /// Reads a theme folder (`<data>/themes/<id>/`). Files and folders whose names start with
    /// a dot are skipped (editors' and systems' own); links are refused.
    pub fn from_dir(dir: &Path) -> Result<Package> {
        let mut files = BTreeMap::new();
        let mut total = 0u64;
        read_dir_into(dir, "", 0, &mut files, &mut total)?;
        Package::from_files(files)
    }

    /// The canonical single-file form.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.files.values().map(|b| b.len() + 128).sum::<usize>() + 12);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.files.len() as u32).to_le_bytes());
        for (path, bytes) in &self.files {
            out.extend_from_slice(&(path.len() as u16).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    /// The SHA-256 of the canonical form: the package's name in a space's policy and cache.
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    pub fn sha_hex(&self) -> String {
        hex(&self.sha256)
    }

    /// Bytes in the canonical form.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The file at `path`.
    pub fn file(&self, path: &str) -> Option<&Arc<[u8]>> {
        self.files.get(path)
    }

    /// The text file at `path`.
    pub fn text(&self, path: &str) -> Option<&str> {
        self.files.get(path).and_then(|b| std::str::from_utf8(b).ok())
    }

    /// Every path, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The package's own sound for `event`, if it has one it can play.
    pub fn sound(&self, event: &str) -> Option<Sound> {
        let s = self.manifest.sounds.get(event)?;
        if s.starts_with("sounds/") {
            // `.ogg` is accepted in packages; FreeSpeak plays `.wav` (and notes) for now.
            decode_wav(self.file(s)?).ok().map(Sound::Pcm)
        } else {
            parse_notes(s).ok().map(Sound::Notes)
        }
    }
}

fn read_dir_into(dir: &Path, prefix: &str, depth: usize, files: &mut BTreeMap<String, Vec<u8>>, total: &mut u64) -> Result<()> {
    if depth >= MAX_PATH_PARTS {
        return Err(bad(format!("{prefix}: folders nest too deeply")));
    }
    let rd = std::fs::read_dir(dir).map_err(|e| Error::storage(format!("{}: {e}", dir.display())))?;
    for ent in rd {
        let ent = ent.map_err(|e| Error::storage(format!("{}: {e}", dir.display())))?;
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let meta = std::fs::symlink_metadata(ent.path()).map_err(|e| Error::storage(format!("{path}: {e}")))?;
        if meta.file_type().is_symlink() {
            return Err(bad(format!("{path} is a link; a theme holds its own files")));
        }
        if meta.is_dir() {
            read_dir_into(&ent.path(), &path, depth + 1, files, total)?;
        } else if meta.is_file() {
            let kind = check_path(&path)?;
            if meta.len() > kind.cap() as u64 {
                return Err(bad(format!("{path} is larger than that kind of file may be")));
            }
            let budget = (MAX_PACKAGE_BYTES - *total).min(kind.cap() as u64);
            if meta.len() > budget || files.len() >= MAX_FILES {
                return Err(bad("the theme folder is larger than a theme may be"));
            }
            use std::io::Read as _;
            let mut bytes = Vec::new();
            std::fs::File::open(ent.path())
                .and_then(|file| file.take(budget + 1).read_to_end(&mut bytes))
                .map_err(|e| Error::storage(format!("{path}: {e}")))?;
            if bytes.len() as u64 > budget {
                return Err(bad(format!("{path} grew past its limit while being read")));
            }
            *total += bytes.len() as u64;
            files.insert(path, bytes);
        }
    }
    Ok(())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A SHA-256 written as 64 lower-case hex digits.
pub fn is_sha_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Checks a downloaded package against what the space announced, before reading anything
/// in it: the size, then the hash, then the strict reader.
pub fn verify_download(bytes: &[u8], sha_hex: &str, size: u64) -> Result<Package> {
    if bytes.len() as u64 != size {
        return Err(bad(format!("the theme is {} bytes, not the {size} the hub announced", bytes.len())));
    }
    if hex(&crate::transfer::sha256_bytes(bytes)) != sha_hex {
        return Err(bad("the theme's hash is not the one the hub announced"));
    }
    Package::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::RgbaImage::new(w, h);
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    /// A PNG's signature, header and an empty data chunk: enough for its size to be read
    /// (the reader stops at the first data chunk), with no pixels to encode.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        let chunk = |out: &mut Vec<u8>, body: &[u8]| {
            out.extend_from_slice(&(body.len() as u32 - 4).to_be_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(&crate::crc32::crc32(body).to_be_bytes());
        };
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        chunk(&mut out, &ihdr);
        chunk(&mut out, b"IDAT");
        chunk(&mut out, b"IEND");
        out
    }

    fn minimal() -> BTreeMap<String, Vec<u8>> {
        let mut f = BTreeMap::new();
        f.insert("theme.toml".to_owned(), b"id = \"demo\"\nname = \"Demo\"\napi = 1\nauthor = \"Ann\"\n".to_vec());
        f.insert("screens/session.rui".to_owned(), b"column { trust_strip() }".to_vec());
        f
    }

    #[test]
    fn a_package_round_trips_through_its_one_encoding() {
        let mut f = minimal();
        f.insert("art/sun.png".into(), png(8, 8));
        f.insert("scripts/seats.lua".into(), b"return {}".to_vec());
        let p = Package::from_files(f).unwrap();
        let bytes = p.to_bytes();
        let q = Package::from_bytes(&bytes).unwrap();
        assert_eq!(q.sha256(), p.sha256());
        assert_eq!(q.size(), bytes.len() as u64);
        assert_eq!(q.manifest.name, "Demo");
        assert_eq!(q.manifest.author, "Ann");
        assert!(q.manifest.accepts_skins);
        assert_eq!(q.paths().collect::<Vec<_>>(), ["art/sun.png", "screens/session.rui", "scripts/seats.lua", "theme.toml"]);
        assert!(is_sha_hex(&p.sha_hex()));
        verify_download(&bytes, &p.sha_hex(), p.size()).unwrap();
    }

    #[test]
    fn malformed_containers_are_refused() {
        let good = Package::from_files(minimal()).unwrap().to_bytes();
        // Cut anywhere.
        for n in [0, 4, 8, 11, 13, good.len() - 1] {
            assert!(Package::from_bytes(&good[..n]).is_err(), "cut at {n}");
        }
        // Trailing bytes.
        let mut long = good.clone();
        long.push(0);
        assert!(Package::from_bytes(&long).is_err());
        // Wrong magic.
        let mut m = good.clone();
        m[0] = b'X';
        assert!(Package::from_bytes(&m).is_err());
        // A count far larger than the bytes.
        let mut c = good.clone();
        c[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Package::from_bytes(&c).is_err());
    }

    fn container(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (p, b) in entries {
            out.extend_from_slice(&(p.len() as u16).to_le_bytes());
            out.extend_from_slice(p.as_bytes());
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        out
    }

    #[test]
    fn duplicate_unordered_and_tricky_paths_are_refused() {
        let toml: &[u8] = b"id = \"d\"\nname = \"D\"\napi = 1\n";
        let rui: &[u8] = b"column {}";
        assert!(Package::from_bytes(&container(&[("screens/session.rui", rui), ("theme.toml", toml)])).is_ok());
        assert!(Package::from_bytes(&container(&[("theme.toml", toml), ("screens/session.rui", rui)])).is_err(), "out of order");
        assert!(Package::from_bytes(&container(&[("screens/session.rui", rui), ("screens/session.rui", rui), ("theme.toml", toml)])).is_err(), "twice");
        for p in [
            "../theme.toml", "art/../../x.png", "/art/x.png", "art\\x.png", "art/X.png", "art//x.png", "art/.x.png", "C:/x.png",
            "art/x.png.", "art/x.exe", "scripts/x.rui", "screens/home.rui", "art/a/b/c/d.png", "art/\u{202e}gnp.png", "theme.toml/x",
        ] {
            assert!(check_path(p).is_err(), "{p:?} was let in");
        }
        let long = format!("art/{}.png", "a".repeat(200));
        assert!(check_path(&long).is_err());
        assert!(check_path("art/rooms/fire.png").is_ok());
    }

    #[test]
    fn oversized_packages_and_files_are_refused_before_reading() {
        // An entry that claims to be larger than its kind may be is refused at its header.
        let mut lying = MAGIC.to_vec();
        lying.extend_from_slice(&1u32.to_le_bytes());
        lying.extend_from_slice(&(10u16).to_le_bytes());
        lying.extend_from_slice(b"theme.toml");
        lying.extend_from_slice(&u32::MAX.to_le_bytes());
        let e = Package::from_bytes(&lying).unwrap_err();
        assert!(e.to_string().contains("larger"), "{e}");
        let mut f = minimal();
        f.insert("scripts/big.lua".into(), vec![b' '; MAX_TEXT_BYTES + 1]);
        assert!(Package::from_files(f).is_err());
        let mut f = minimal();
        for i in 0..MAX_FILES {
            f.insert(format!("scripts/s{i}.lua"), b"return {}".to_vec());
        }
        assert!(Package::from_files(f).is_err(), "too many files");
        assert!(Package::from_bytes(&vec![0u8; (MAX_PACKAGE_BYTES + 128 * 1024) as usize]).is_err());
    }

    #[test]
    fn pictures_that_claim_huge_canvases_are_refused() {
        let mut f = minimal();
        f.insert("art/big.png".into(), png(MAX_IMAGE_SIDE + 1, 1));
        assert!(Package::from_files(f).is_err());
        let mut f = minimal();
        f.insert("art/fake.png".into(), b"not a picture".to_vec());
        assert!(Package::from_files(f).is_err());
        let mut f = minimal();
        f.insert("art/evil.svg".into(), b"<svg><script>alert(1)</script></svg>".to_vec());
        assert!(Package::from_files(f).is_err());
    }

    #[test]
    fn a_hash_or_size_that_does_not_match_the_announcement_is_refused() {
        let p = Package::from_files(minimal()).unwrap();
        let bytes = p.to_bytes();
        assert!(verify_download(&bytes, &p.sha_hex(), p.size() + 1).is_err());
        let other = "0".repeat(64);
        assert!(verify_download(&bytes, &other, p.size()).is_err());
        let mut swapped = bytes.clone();
        let n = swapped.len() - 1;
        swapped[n] ^= 1;
        assert!(verify_download(&swapped, &p.sha_hex(), p.size()).is_err(), "same size, other bytes");
    }

    #[test]
    fn manifests_are_strict_and_say_the_line() {
        let ok = Manifest::parse(
            "# a theme\nid = \"camp\"\nname = \"Camp\"\napi = 1\naccepts_skins = false\nscreens = [\"session\", \"narrow\"]\n\n[sounds]\njoin = \"523@0+90 784@80+140\"\n\n[room_art]\nfire = \"Campfire\"\n",
        )
        .unwrap();
        assert!(!ok.accepts_skins);
        assert_eq!(ok.screens, ["narrow", "session"]);
        assert_eq!(ok.room_art.get("fire").map(String::as_str), Some("Campfire"));
        for (bad_text, line) in [
            ("id = \"x\"\nname = \"X\"\napi = 1\nid = \"y\"\n", "theme.toml:4"),
            ("id = \"x\"\nname = \"X\"\napi = 1\nshader = \"x\"\n", "theme.toml:4"),
            ("id = \"x\"\nname = \"X\"\napi = 99\n", "theme API 99"),
            ("id = \"X Y\"\nname = \"X\"\napi = 1\n", "id is"),
            ("id = \"x\"\nname = \"X\u{202e}\"\napi = 1\n", "name is one line"),
            ("id = \"x\"\nname = \"X\"\napi = 1\n[sounds]\nboom = \"1@0+1\"\n", "theme.toml:5"),
            ("id = \"x\"\nname = \"X\"\napi = 1\nscreens = [\"home\"]\n", "theme.toml:4"),
            ("id = \"x\"\nname = \"X\n", "theme.toml:2"),
        ] {
            let e = Manifest::parse(bad_text).unwrap_err().to_string();
            assert!(e.contains(line), "{bad_text:?}: {e}");
        }
    }

    #[test]
    fn pixel_art_sheets_and_sounds_are_checked() {
        let px = "palette\n. clear\nr #d04020\na accent\nstate idle 0\n.r.\nrar\nstate talk 6\n.a.\naaa\nframe\n.r.\nrrr\n";
        let p = parse_pixel("art/fire.pixel", px).unwrap();
        assert_eq!(p.states.len(), 2);
        assert_eq!(p.states[1].2.len(), 2);
        let e = parse_pixel("art/fire.pixel", "palette\n. clear\nstate idle\n.x.\n").unwrap_err().to_string();
        assert!(e.contains("art/fire.pixel:4"), "{e}");
        assert!(parse_pixel("a", "palette\n. clear\nstate idle\n..\n...\n").is_err(), "ragged rows");
        let s = parse_sheet("art/fire.sheet", "image = art/fire.png\ncell = 16x16\nstate idle = 0,1,2 @ 6\n").unwrap();
        assert_eq!(s.states[0].1, [0, 1, 2]);
        assert!(parse_sheet("x", "image = ../x.png\ncell = 1x1\nstate a = 0\n").is_err());
        let mut f = minimal();
        f.insert("art/fire.png".into(), png(32, 16));
        f.insert("art/fire.sheet".into(), b"image = art/fire.png\ncell = 16x16\nstate idle = 0,1,2\n".to_vec());
        assert!(Package::from_files(f).unwrap_err().to_string().contains("past the 2"));
        assert!(parse_notes("523@0+90 784@80+140").is_ok());
        assert!(parse_notes("5@0+90").is_err());
        assert!(parse_notes("523@2990+90").is_err());
        // A tiny WAV: 8-bit mono 8 kHz, 4 samples.
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 1, 0]);
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 8, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[128, 255, 0, 128]);
        assert_eq!(decode_wav(&wav).unwrap().len(), 24);
        let mut short = wav.clone();
        short.truncate(short.len() - 2);
        assert!(decode_wav(&short).is_err(), "a chunk past the end");
    }

    /// Red team (November 2026): each finding on packages, as a regression test.
    #[test]
    fn red_team_notes_cannot_wrap_past_the_limit() {
        assert!(parse_notes("523@1+4294967295").is_err());
        assert!(parse_notes("523@4294967295+1").is_err());
    }

    #[test]
    fn red_team_many_pictures_cannot_add_up_past_the_budget() {
        let mut f = minimal();
        // Each within its own limit (4096 x 4096), together past the package's.
        for i in 0..5 {
            f.insert(format!("art/p{i}.png"), png_header(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE));
        }
        assert!(Package::from_files(f).unwrap_err().to_string().contains("pixels in all"));
    }

    #[test]
    fn red_team_svg_is_checked_by_its_tags_not_its_spelling() {
        let fine = r##"<?xml version="1.0"?>
<!-- drawn by hand -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10">
  <defs><linearGradient id="g"><stop offset="0" stop-color="#fff"/></linearGradient></defs>
  <style><![CDATA[ .a { fill: url(#g); } ]]></style>
  <rect class="a" width="10" height="10" fill="url(#g)"/><use xlink:href="#g"/>
  <title xml:lang="en">Sun &amp; sea &lt;3</title>
</svg>"##;
        assert_eq!(check_svg(fine), Ok(()));
        for evil in [
            "<svg><svg:script>alert(1)</svg:script></svg>",
            "<svg><SCRIPT>alert(1)</SCRIPT></svg>",
            "<svg><rect onload=\"alert(1)\"/></svg>",
            "<svg><rect OnClick='x'/></svg>",
            "<svg><use href=\"https://example.com/a.svg#x\"/></svg>",
            "<svg><use xlink:href='//example.com/x'/></svg>",
            "<svg><image href=\"#x\"/></svg>",
            "<svg><x:foreignObject/></svg>",
            "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg/>",
            "<svg><rect style=\"fill:url(https://example.com/p)\"/></svg>",
            "<svg><style>@import 'x.css';</style></svg>",
            "<svg><a href=\"#x\"><rect/></a></svg>",
            "<svg><?xml-stylesheet href=\"x.css\"?></svg>",
            "<svg><set attributeName=\"href\" to=\"https://x\"/></svg>",
            "<svg><rect style=\"fill: u\\72l(https://example.com/p)\"/></svg>",
            // Character references decode into what the text check looks for.
            "<svg><rect style=\"fill: &#x75;rl(https://example.com/p)\"/></svg>",
            "<svg><style>&#64;import 'x.css';</style></svg>",
            "<svg><style>&#x40;import 'x.css';</style></svg>",
            "<svg><use xlink:href=\"&#x6a;avascript:alert(1)\"/></svg>",
            "<svg><rect style=\"fill:&#117;rl(https://x)\"/></svg>",
            "<svg><rect fill=\"&nbsp;\"/></svg>",
            // A namespace the checks do not know.
            "<svg xmlns:ev=\"http://www.w3.org/2001/xml-events\"><rect ev:event=\"click\" ev:handler=\"#h\"/></svg>",
        ] {
            assert!(check_svg(evil).is_err(), "{evil}");
        }
        let mut f = minimal();
        f.insert("art/bad.svg".into(), vec![b'<', b's', 0xff, b'>']);
        assert!(Package::from_files(f).is_err(), "an SVG that isn't UTF-8 is refused, not let through unread");
    }

    #[test]
    fn red_team_names_cannot_hide_or_reorder_text() {
        for c in ['\u{200B}', '\u{200D}', '\u{2028}', '\u{2029}', '\u{FEFF}', '\u{2060}', '\u{202E}'] {
            let text = format!("id = \"x\"\nname = \"Tradi{c}tional\"\napi = 1\n");
            assert!(Manifest::parse(&text).is_err(), "{:?}", c);
        }
    }

    #[test]
    fn folders_skip_dot_files_and_refuse_strays() {
        let dir = std::env::temp_dir().join(format!("fs-theme-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("screens")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        for (p, b) in minimal() {
            std::fs::write(dir.join(&p), b).unwrap();
        }
        std::fs::write(dir.join(".DS_Store"), b"x").unwrap();
        std::fs::write(dir.join(".git/config"), b"x").unwrap();
        let p = Package::from_dir(&dir).unwrap();
        assert_eq!(p.manifest.id, "demo");
        std::fs::write(dir.join("run.exe"), b"MZ").unwrap();
        assert!(Package::from_dir(&dir).unwrap_err().to_string().contains("run.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
