//! The words on screen, in the language the user picked.
//!
//! The English text in the code is the key. `t("Send")` gives the text for
//! "Send" in the language in use, or "Send" itself when that language has
//! no entry for it, so a half-finished translation still works. `tf!` does
//! the same for text with values in it: `tf!("Watch {}", name)`.
//!
//! A language is one plain-text `.flang` file. Nothing in it is executed.
//! FreeSpeak ships some, and reads more from the `langs` folder in the data
//! directory. `lang/template.flang` in the repository lists every text the
//! app can show, and a test keeps it complete.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
use std::sync::{Mutex, RwLock};

/// A language file is at most this long.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// And holds at most this many texts.
pub const MAX_ENTRIES: usize = 8192;
/// One text is at most this long.
pub const MAX_TEXT_BYTES: usize = 4096;
/// A font named by a language file is at most this large.
pub const MAX_FONT_BYTES: u64 = 32 * 1024 * 1024;

/// Languages that ship inside the app: (code, file text).
const SHIPPED: &[(&str, &str)] = &[
    ("es", include_str!("../../../lang/es.flang")),
    ("zh-Hans", include_str!("../../../lang/zh-Hans.flang")),
    ("hi", include_str!("../../../lang/hi.flang")),
    ("ar", include_str!("../../../lang/ar.flang")),
    ("fr", include_str!("../../../lang/fr.flang")),
    ("pt-BR", include_str!("../../../lang/pt-BR.flang")),
    ("ru", include_str!("../../../lang/ru.flang")),
    ("ja", include_str!("../../../lang/ja.flang")),
    ("de", include_str!("../../../lang/de.flang")),
    ("bn", include_str!("../../../lang/bn.flang")),
];

/// A language as offered in Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// What is stored in the settings: "en", a shipped code, or a file's name without `.flang`.
    pub code: String,
    /// The language's own name for itself: "Español".
    pub name: String,
}

/// A parsed language file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Language {
    pub name: String,
    pub code: String,
    /// A font file beside the language file, for a script the shipped fonts lack.
    pub font: Option<String>,
    /// How the language counts (`plural_form`); "one-other" when not given.
    pub plural: Option<String>,
    /// Written right to left (`direction = "rtl"`); when the file does not say, taken from
    /// its code (Arabic, Hebrew, Persian, Urdu and the other right-to-left languages).
    pub rtl: bool,
    pub text: HashMap<String, String>,
}

type Table = HashMap<String, &'static str>;

/// The texts of the language in use. Empty for English.
static IN_USE: RwLock<Option<&'static Table>> = RwLock::new(None);
/// Tables already built, by code, so picking a language twice builds it once.
static BUILT: Mutex<Option<HashMap<String, &'static Table>>> = Mutex::new(None);
/// The extra font of the language in use, if it named one that could be read.
static FONT: RwLock<Option<&'static [u8]>> = RwLock::new(None);
/// The language in use is written right to left.
static RTL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Languages written right to left, by their primary tag.
const RTL_CODES: [&str; 12] = ["ar", "arc", "ckb", "dv", "fa", "he", "ks", "ps", "sd", "ug", "ur", "yi"];

/// Whether a language code names a right-to-left language (`ar`, `he-IL`, `fa_IR`, `ku-Arab`).
pub fn code_is_rtl(code: &str) -> bool {
    let code = code.to_ascii_lowercase().replace('_', "-");
    let mut parts = code.split('-');
    let primary = parts.next().unwrap_or("");
    RTL_CODES.contains(&primary) || parts.any(|p| matches!(p, "arab" | "hebr" | "thaa" | "syrc" | "nkoo" | "adlm" | "rohg"))
}

/// Whether the language in use is written right to left: the window then lays out mirrored.
pub fn is_rtl() -> bool {
    RTL.load(std::sync::atomic::Ordering::Relaxed)
}

/// The note shown after a restore finished.
pub fn tf_restore_done(old: &std::path::Path) -> String {
    crate::tf!("Restored from your backup. Your previous data is kept in {}.", old.display())
}

/// The text for `english` in the language in use.
pub fn t(english: &'static str) -> &'static str {
    let table = *IN_USE.read().unwrap_or_else(|e| e.into_inner());
    table.and_then(|t| t.get(english).copied()).unwrap_or(english)
}

/// `english` in the language in use, for words that come from elsewhere while running
/// (RemedyUI's board editor names its buttons in English and asks the app to translate).
pub fn translate(english: &str) -> String {
    lookup(english).map_or_else(|| english.to_owned(), str::to_owned)
}

/// The text for words that are only known while running, such as an error
/// from the engine. Nothing when the language has no entry for them.
fn lookup(english: &str) -> Option<&'static str> {
    let table = *IN_USE.read().unwrap_or_else(|e| e.into_inner());
    table.and_then(|t| t.get(english).copied())
}

/// The values in `text` if it has the shape of `pattern`, whose `{}` mark
/// where a value goes: "connect {}: {}" matches "connect 10.0.0.2:7420: refused".
/// Each literal part is found in order; a value is whatever lies between.
fn match_pattern<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let parts: Vec<&str> = pattern.split("{}").collect();
    if parts.len() < 2 {
        return None;
    }
    let mut rest = text.strip_prefix(parts[0])?;
    let mut values = Vec::with_capacity(parts.len() - 1);
    for (i, lit) in parts.iter().enumerate().skip(1) {
        let last = i == parts.len() - 1;
        let at = if last {
            if !rest.ends_with(lit) {
                return None;
            }
            rest.len() - lit.len()
        } else if lit.is_empty() {
            // Two values side by side cannot be told apart; the first is empty.
            0
        } else {
            rest.find(lit)?
        };
        values.push(&rest[..at]);
        rest = &rest[at + lit.len()..];
    }
    Some(values)
}

/// A message with values in it, in the language in use, when the language
/// file has its pattern: the words translated, the values as they were.
fn lookup_with_values(english: &str) -> Option<String> {
    let table = (*IN_USE.read().unwrap_or_else(|e| e.into_inner()))?;
    with_values(table, english)
}

fn with_values(table: &Table, english: &str) -> Option<String> {
    // The most specific pattern wins: the one with the most of its own words,
    // so "{} bytes" does not take a message another pattern spells out.
    let (_, theirs, values) = table
        .iter()
        // Counted texts ("{} bytes || {} byte") are for `tn`, which picks the form: as a
        // pattern their translation would show every form at once.
        .filter(|(pattern, theirs)| pattern.contains("{}") && !theirs.contains(FORMS))
        .filter_map(|(pattern, theirs)| {
            let values = match_pattern(pattern, english)?;
            Some((pattern.len() - 2 * values.len(), *theirs, values))
        })
        .max_by_key(|(words, _, _)| *words)?;
    let shown: Vec<&dyn Display> = values.iter().map(|v| v as &dyn Display).collect();
    Some(fill_into(theirs, &shown))
}

/// An error, in the language in use as far as it can be. The engine words
/// its errors in English as "<kind> error: <what happened>". The kind is
/// translated, and so is what happened when the language file lists it,
/// either as it is or as a pattern with `{}` where a value (a path, a
/// number, another error) goes; the values stay as the engine wrote them.
pub fn error(e: &dyn Display) -> String {
    let english = e.to_string();
    if let Some(theirs) = lookup(&english) {
        return theirs.to_owned();
    }
    let kinds = [
        ("io error", t("io error")),
        ("protocol error", t("protocol error")),
        ("crypto error", t("crypto error")),
        ("mls error", t("mls error")),
        ("invite error", t("invite error")),
        ("identity error", t("identity error")),
        ("storage error", t("storage error")),
    ];
    // What happened, listed as it is, beats any pattern: a pattern could take part of it.
    let split = kinds.iter().find_map(|(kind, theirs)| Some((*theirs, english.strip_prefix(kind)?.strip_prefix(": ")?)));
    if let Some((kind, what)) = split {
        if let Some(exact) = lookup(what) {
            return format!("{kind}: {exact}");
        }
    }
    if let Some(theirs) = lookup_with_values(&english) {
        return theirs;
    }
    if let Some((kind, what)) = split {
        let what = lookup_with_values(what).unwrap_or_else(|| what.to_owned());
        return format!("{kind}: {what}");
    }
    english
}

/// Where a language keeps the name of its plural rule in its table. No text
/// the app asks for has a NUL in it.
const PLURAL_KEY: &str = "\0plural";
/// The language's code, kept in its table beside the texts.
const CODE_KEY: &str = "\0code";

/// The code of the language in use (`en` when none is loaded).
pub fn code() -> &'static str {
    let table = *IN_USE.read().unwrap_or_else(|e| e.into_inner());
    table.and_then(|t| t.get(CODE_KEY).copied()).unwrap_or("en")
}

/// `word` as it reads inside a sentence: lowercased, except in a language
/// that writes its nouns with a capital (German), where it stays as it is.
pub fn within_sentence(word: &str) -> String {
    let code = code();
    if code == "de" || code.starts_with("de-") {
        word.to_owned()
    } else {
        word.to_lowercase()
    }
}
/// Between the forms of a counted text in a language file.
pub const FORMS: &str = " || ";

/// Which form of a counted text a number takes, by the rules a language
/// names in its `plural` heading (whole numbers, as the Unicode plural rules
/// give them). The forms are written in this order.
pub fn plural_form(rule: &str, n: u64) -> usize {
    let (m10, m100) = (n % 10, n % 100);
    match rule {
        // Japanese, Chinese, Korean, Vietnamese, Thai, Indonesian…
        "none" => 0,
        // French, Brazilian Portuguese: 0 and 1 are "one".
        "zero-one" => usize::from(n > 1),
        // Russian, Ukrainian, Belarusian, Serbian, Croatian, Bosnian.
        "slavic" => {
            if m10 == 1 && m100 != 11 {
                0
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                1
            } else {
                2
            }
        }
        // Polish.
        "polish" => {
            if n == 1 {
                0
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                1
            } else {
                2
            }
        }
        // Czech, Slovak.
        "czech" => match n {
            1 => 0,
            2..=4 => 1,
            _ => 2,
        },
        // Arabic: zero, one, two, few, many, other.
        "arabic" => match (n, m100) {
            (0, _) => 0,
            (1, _) => 1,
            (2, _) => 2,
            (_, 3..=10) => 3,
            (_, 11..=99) => 4,
            _ => 5,
        },
        // English, Spanish, German, Italian, Dutch, Swedish… ("one-other").
        _ => usize::from(n != 1),
    }
}

/// A counted text: `tn(n, "{} member", "{} members")`. The English is
/// chosen as English counts; a translation gives one form per form of its
/// language's plural rule, separated by " || ", and the right one is used.
pub fn tn(n: u64, one: &'static str, other: &'static str) -> String {
    let table = *IN_USE.read().unwrap_or_else(|e| e.into_inner());
    let shown: [&dyn Display; 1] = [&n];
    match table.and_then(|t| t.get(other).map(|theirs| (t, *theirs))) {
        Some((t, theirs)) => {
            let rule = t.get(PLURAL_KEY).copied().unwrap_or("one-other");
            let forms: Vec<&str> = theirs.split(FORMS).collect();
            let form = forms.get(plural_form(rule, n)).or(forms.last()).copied().unwrap_or(theirs);
            fill_into(form, &shown)
        }
        None => fill_into(if n == 1 { one } else { other }, &shown),
    }
}

/// The text for `english` with its `{}` places filled from `values`, in order.
/// A translation may reorder them by writing `{0}`, `{1}`.
pub fn fill(english: &'static str, values: &[&dyn Display]) -> String {
    fill_into(t(english), values)
}

/// Translate text that has values in it: `tf!("Watch {}", name)`.
#[macro_export]
macro_rules! tf {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::lang::fill($text, &[$(&$value as &dyn ::std::fmt::Display),*])
    };
}

/// A text kept for translation where `t` cannot run, such as static data
/// built before any language is in use. It is the English as written; show
/// it through `t` so the language in use applies.
#[macro_export]
macro_rules! tk {
    ($text:literal) => {
        $text
    };
}

fn fill_into(pattern: &str, values: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut next = 0usize;
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inside = &after[..close];
        let index = if inside.is_empty() {
            next += 1;
            Some(next - 1)
        } else {
            inside.parse::<usize>().ok()
        };
        match index.and_then(|i| values.get(i)) {
            Some(v) => out.push_str(&v.to_string()),
            // Not a place this text has a value for: leave it as written.
            None => {
                out.push('{');
                out.push_str(inside);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The places for values in a text, as a sorted list of which value each
/// uses. `"{} of {}"` and `"{1} / {0}"` both give `[0, 1]`.
pub fn places(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut next = 0usize;
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let inside = &after[..close];
        if inside.is_empty() {
            found.push(next);
            next += 1;
        } else if let Ok(i) = inside.parse::<usize>() {
            found.push(i);
        }
        rest = &after[close + 1..];
    }
    found.sort_unstable();
    found
}

fn unquote(s: &str) -> Result<(String, &str), String> {
    let s = s.trim_start();
    let Some(body) = s.strip_prefix('"') else {
        return Err("a text must start with a double quote".into());
    };
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &body[i + 1..])),
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                _ => return Err("only \\n, \\\" and \\\\ may follow a backslash".into()),
            },
            c => out.push(c),
        }
    }
    Err("a text is missing its closing double quote".into())
}

/// Write a text the way a language file holds it.
#[cfg(test)]
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Read a language file. A line is a comment (`#`), a heading (`name`,
/// `code`, `font`), or `"English" = "Translation"`. An entry with an empty
/// translation, or whose places for values do not match the English, is left
/// out, so the English shows instead of something broken.
pub fn parse(text: &str) -> Result<Language, String> {
    if text.len() > MAX_FILE_BYTES {
        return Err("the language file is too large".into());
    }
    if text.contains('\0') {
        return Err("the language file contains a NUL byte".into());
    }
    let mut lang = Language::default();
    let mut direction_said = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |why: String| format!("line {}: {why}", n + 1);
        if line.starts_with('"') {
            let (english, rest) = unquote(line).map_err(at)?;
            let Some(rest) = rest.trim_start().strip_prefix('=') else {
                return Err(at("expected = after the English text".into()));
            };
            let (theirs, tail) = unquote(rest).map_err(at)?;
            if !tail.trim().is_empty() {
                return Err(at("nothing may follow the translation".into()));
            }
            if english.len() > MAX_TEXT_BYTES || theirs.len() > MAX_TEXT_BYTES {
                return Err(at("a text is too long".into()));
            }
            if lang.text.len() >= MAX_ENTRIES {
                return Err(at("too many texts".into()));
            }
            // A counted text has several forms; each must keep the places.
            if !theirs.is_empty() && theirs.split(FORMS).all(|form| places(&english) == places(form)) {
                lang.text.insert(english, theirs);
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(at("not a heading or a text".into()));
        };
        let (value, tail) = unquote(value).map_err(at)?;
        if !tail.trim().is_empty() || value.len() > 128 {
            return Err(at("a heading's value is one short quoted text".into()));
        }
        match key.trim() {
            "name" => lang.name = value,
            "code" => lang.code = value,
            "direction" => {
                lang.rtl = match value.as_str() {
                    "rtl" => true,
                    "ltr" => false,
                    _ => return Err(at(format!("direction is ltr or rtl, not {value}"))),
                };
                direction_said = true;
            }
            "plural" => {
                if !["one-other", "none", "zero-one", "slavic", "polish", "czech", "arabic"].contains(&value.as_str()) {
                    return Err(at(format!("unknown plural rule {value}")));
                }
                lang.plural = Some(value);
            }
            "font" => {
                // A bare file name: it is looked for beside the language file only.
                let plain = !value.is_empty()
                    && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                    && !value.starts_with('.');
                if !plain {
                    return Err(at("font must be a plain file name".into()));
                }
                lang.font = Some(value);
            }
            other => return Err(at(format!("unknown heading {other}"))),
        }
    }
    if lang.name.trim().is_empty() {
        return Err("the language file has no name".into());
    }
    if !direction_said {
        lang.rtl = code_is_rtl(&lang.code);
    }
    Ok(lang)
}

fn user_file(dir: &Path, code: &str) -> Option<std::path::PathBuf> {
    let plain = !code.is_empty() && code.len() <= 64 && code.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    plain.then(|| dir.join(format!("{code}.flang")))
}

fn read_user(dir: &Path, code: &str) -> Result<Language, String> {
    let path = user_file(dir, code).ok_or("not a language name")?;
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES as u64 {
        return Err("the language file is too large".into());
    }
    parse(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)
}

/// Every language on offer: English, the shipped ones, then the files in
/// `dir` that can be read. A file with a shipped language's name replaces it.
pub fn offers(dir: &Path) -> Vec<Offer> {
    let mut out = vec![Offer { code: "en".into(), name: "English".into() }];
    for (code, text) in SHIPPED {
        if let Ok(l) = parse(text) {
            out.push(Offer { code: (*code).into(), name: l.name });
        }
    }
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension().and_then(|x| x.to_str()) == Some("flang")).then(|| p.file_stem()?.to_str().map(str::to_owned))?
        })
        .collect();
    files.sort();
    for code in files.into_iter().take(256) {
        let Ok(l) = read_user(dir, &code) else { continue };
        match out.iter_mut().find(|o| o.code == code) {
            Some(o) => o.name = l.name,
            None if code != "en" => out.push(Offer { code, name: l.name }),
            None => {}
        }
    }
    out
}

/// The system's language as a tag like "es-MX", if it can be told.
pub fn system_language() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85];
        // SAFETY: the buffer and its length in UTF-16 units match.
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n > 1 {
            return Some(String::from_utf16_lossy(&buf[..n as usize - 1]));
        }
        None
    }
    #[cfg(not(windows))]
    {
        // LANGUAGE is a list in order of preference; the others are one locale.
        ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| {
            let v = std::env::var(k).ok()?;
            let first = v.split(':').next()?.split(['.', '@']).next()?.trim().to_string();
            (!first.is_empty() && first != "C" && first != "POSIX").then_some(first)
        })
    }
}

/// The offered language closest to `system`: the same tag ("pt-BR" for
/// pt_BR), else the same language ("es" for es-MX, or "pt-BR" for plain
/// pt). Chinese matches only in the same script: zh-CN finds zh-Hans,
/// zh-TW does not. English, or nothing close, gives `None`, which leaves English.
pub fn best_match(system: &str, offered: &[String]) -> Option<String> {
    let norm = |s: &str| s.trim().replace('_', "-").to_ascii_lowercase();
    let primary = |s: &str| s.split('-').next().unwrap_or("").to_string();
    let sys = norm(system);
    if sys.is_empty() || primary(&sys) == "en" {
        return None;
    }
    // Chinese comes in two scripts; a reader of one is not offered the other.
    let script = |s: &str| {
        let parts: Vec<&str> = s.split('-').collect();
        let region = parts.iter().any(|p| matches!(*p, "tw" | "hk" | "mo"));
        let traditional = parts.contains(&"hant") || (region && !parts.contains(&"hans"));
        (parts.first() == Some(&"zh")).then_some(traditional)
    };
    let exact = offered.iter().find(|o| norm(o) == sys);
    let same = || offered.iter().find(|o| primary(&norm(o)) == primary(&sys) && script(&norm(o)) == script(&sys));
    exact.or_else(same).filter(|o| norm(o) != "en").cloned()
}

/// Put a language in use. `dir` is the `langs` folder of the data directory.
/// "en", an empty code, or a language that cannot be read gives English;
/// the reason is returned so it can be shown.
pub fn set(dir: &Path, code: &str) -> Result<(), String> {
    let use_table = |table: Option<&'static Table>, font: Option<&'static [u8]>| {
        *IN_USE.write().unwrap_or_else(|e| e.into_inner()) = table;
        *FONT.write().unwrap_or_else(|e| e.into_inner()) = font;
    };
    RTL.store(false, std::sync::atomic::Ordering::Relaxed);
    if code.is_empty() || code == "en" {
        use_table(None, None);
        return Ok(());
    }
    // A file in the folder wins over a shipped language of the same name.
    let from_file = read_user(dir, code);
    let lang = match from_file {
        Ok(l) => l,
        Err(why) => match SHIPPED.iter().find(|(c, _)| *c == code) {
            Some((_, text)) => parse(text)?,
            None => {
                use_table(None, None);
                return Err(why);
            }
        },
    };
    let font = lang.font.as_ref().and_then(|name| {
        let path = dir.join(name);
        let size = std::fs::metadata(&path).ok()?.len();
        (size <= MAX_FONT_BYTES).then(|| std::fs::read(&path).ok())?
    });
    let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    let cache = built.get_or_insert_with(HashMap::new);
    // The texts live for the rest of the run, so `t` can hand them out
    // without copying. Built once for each language.
    let table: &'static Table = match cache.get(code) {
        Some(t) => t,
        None => {
            let rule = lang.plural.clone().unwrap_or_else(|| "one-other".into());
            let mut table: Table = lang.text.into_iter().map(|(k, v)| (k, &*Box::leak(v.into_boxed_str()))).collect();
            table.insert(PLURAL_KEY.to_owned(), Box::leak(rule.into_boxed_str()));
            table.insert(CODE_KEY.to_owned(), Box::leak(code.to_owned().into_boxed_str()));
            let table: &'static Table = Box::leak(Box::new(table));
            cache.insert(code.to_owned(), table);
            table
        }
    };
    use_table(Some(table), font.map(|f| &*Box::leak(f.into_boxed_slice())));
    RTL.store(lang.rtl, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// The extra font of the language in use.
pub fn font() -> Option<&'static [u8]> {
    *FONT.read().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_to_left_languages_are_known_by_code_or_said_in_the_file() {
        assert!(code_is_rtl("ar"));
        assert!(code_is_rtl("he-IL"));
        assert!(code_is_rtl("fa_IR"));
        assert!(code_is_rtl("ku-Arab"));
        assert!(!code_is_rtl("es"));
        assert!(!code_is_rtl("en-GB"));
        let file = |extra: &str, code: &str| format!("name = \"Test\"\ncode = \"{code}\"\n{extra}");
        assert!(parse(&file("", "ar")).expect("valid").rtl);
        assert!(parse(&file("direction = \"rtl\"\n", "xx")).expect("valid").rtl);
        assert!(!parse(&file("direction = \"ltr\"\n", "ar")).expect("valid").rtl);
        assert!(parse(&file("direction = \"up\"\n", "xx")).is_err());
        let es = parse(SHIPPED.iter().find(|(c, _)| *c == "es").map(|(_, t)| *t).unwrap_or_default()).expect("Spanish");
        assert!(!es.rtl, "Spanish stays left to right");
    }

    #[test]
    fn counted_texts_pick_the_form_their_language_uses() {
        let one_other: Vec<usize> = [0, 1, 2, 5, 21].iter().map(|n| plural_form("one-other", *n)).collect();
        assert_eq!(one_other, vec![1, 0, 1, 1, 1]);
        let slavic: Vec<usize> = [1, 2, 5, 11, 12, 21, 22, 25, 111].iter().map(|n| plural_form("slavic", *n)).collect();
        assert_eq!(slavic, vec![0, 1, 2, 2, 2, 0, 1, 2, 2]);
        assert_eq!(plural_form("polish", 21), 2);
        assert_eq!(plural_form("zero-one", 0), 0);
        assert_eq!(plural_form("arabic", 103), 3);
        assert_eq!(plural_form("none", 7), 0);
        // English with no language in use.
        assert_eq!(tn(1, "{} member", "{} members"), "1 member");
        assert_eq!(tn(3, "{} member", "{} members"), "3 members");
        // A file's forms must each keep the value's place.
        let ok = parse("name = \"T\"\nplural = \"slavic\"\n\"{} members\" = \"{} участник || {} участника || {} участников\"\n").unwrap();
        assert_eq!(ok.plural.as_deref(), Some("slavic"));
        assert!(ok.text.contains_key("{} members"));
        let bad = parse("name = \"T\"\n\"{} members\" = \"{} miembro || miembros\"\n").unwrap();
        assert!(!bad.text.contains_key("{} members"), "a form without the number was taken");
        assert!(parse("name = \"T\"\nplural = \"klingon\"\n").is_err());
    }

    #[test]
    fn a_message_with_values_matches_its_pattern() {
        assert_eq!(match_pattern("connect {}: {}", "connect 10.0.0.2:7420: refused"), Some(vec!["10.0.0.2:7420", "refused"]));
        assert_eq!(match_pattern("curl failed ({}): {}{}", "curl failed (exit 7): boom"), Some(vec!["exit 7", "", "boom"]));
        assert_eq!(match_pattern("bad port in {}", "bad port in http://x"), Some(vec!["http://x"]));
        assert_eq!(match_pattern("bad port in {}", "good port in x"), None);
        assert_eq!(match_pattern("{} bytes", "12 bytes"), Some(vec!["12"]));
        assert_eq!(match_pattern("no values", "no values"), None);
        // Translated with the values kept, in the translation's own order.
        let shown: Vec<&dyn Display> = vec![&"a.txt", &"denied"];
        assert_eq!(fill_into("no se pudo abrir {0}: {1}", &shown), "no se pudo abrir a.txt: denied");
    }

    #[test]
    fn the_system_language_finds_the_closest_offer() {
        let offered: Vec<String> = ["en", "es", "pt_BR", "fr-CA"].iter().map(|s| s.to_string()).collect();
        let pick = |s: &str| best_match(s, &offered);
        assert_eq!(pick("es-MX").as_deref(), Some("es"));
        assert_eq!(pick("es").as_deref(), Some("es"));
        assert_eq!(pick("pt-BR").as_deref(), Some("pt_BR"));
        assert_eq!(pick("pt-PT").as_deref(), Some("pt_BR"));
        assert_eq!(pick("fr_FR").as_deref(), Some("fr-CA"));
        assert_eq!(pick("en-GB"), None);
        let chinese: Vec<String> = ["en", "zh-Hans"].iter().map(|s| s.to_string()).collect();
        assert_eq!(best_match("zh-CN", &chinese).as_deref(), Some("zh-Hans"));
        assert_eq!(best_match("zh_SG", &chinese).as_deref(), Some("zh-Hans"));
        assert_eq!(best_match("zh-Hans-HK", &chinese).as_deref(), Some("zh-Hans"));
        assert_eq!(best_match("zh-TW", &chinese), None, "Traditional readers are not given Simplified");
        assert_eq!(best_match("zh-HK", &chinese), None);
        assert_eq!(best_match("zh-Hant", &chinese), None);
        assert_eq!(pick("de-DE"), None);
        assert_eq!(pick(""), None);
    }

    #[test]
    fn values_fill_their_places_in_any_order() {
        assert_eq!(fill_into("Watch {}", &[&"Maple"]), "Watch Maple");
        assert_eq!(fill_into("{} of {}", &[&3, &9]), "3 of 9");
        assert_eq!(fill_into("{1} / {0}", &[&3, &9]), "9 / 3");
        assert_eq!(fill_into("no places", &[&1]), "no places");
        assert_eq!(fill_into("{} and {}", &[&"one"]), "one and {}", "a place with no value is left as written");
        assert_eq!(fill_into("{name} {", &[&1]), "{name} {");
        assert_eq!(places("{} of {}"), vec![0, 1]);
        assert_eq!(places("{1} / {0}"), vec![0, 1]);
        assert_eq!(places("plain"), Vec::<usize>::new());
    }

    #[test]
    fn a_language_file_is_read_and_bounded() {
        let src = "# a comment\nname = \"Deutsch\"\ncode = \"de\"\n\"Send\" = \"Senden\"\n\"Watch {}\" = \"{} ansehen\"\n\"A \\\"quote\\\"\\n\" = \"Ein \\\"Zitat\\\"\\n\"\n";
        let l = parse(src).unwrap();
        assert_eq!((l.name.as_str(), l.code.as_str()), ("Deutsch", "de"));
        assert_eq!(l.text["Send"], "Senden");
        assert_eq!(l.text["Watch {}"], "{} ansehen");
        assert_eq!(l.text["A \"quote\"\n"], "Ein \"Zitat\"\n");
        // Left out: an empty translation, and one whose places do not match.
        let l = parse("name = \"X\"\n\"Send\" = \"\"\n\"Watch {}\" = \"ansehen\"\n\"{} of {}\" = \"{1} von {0}\"\n").unwrap();
        assert_eq!(l.text.len(), 1);
        assert_eq!(l.text["{} of {}"], "{1} von {0}");
        for bad in [
            "\"Send\" = \"Senden\"\n",
            "name = \"X\"\nSend = Senden\n",
            "name = \"X\"\n\"Send\" \"Senden\"\n",
            "name = \"X\"\n\"Send\" = \"Senden\" extra\n",
            "name = \"X\"\n\"Send = \"Senden\n",
            "name = \"X\"\n\"a\\q\" = \"b\"\n",
            "name = \"X\"\nfont = \"../evil.ttf\"\n",
            "name = \"X\"\nfont = \"C:\\\\x.ttf\"\n",
            "name = \"X\"\nrun = \"calc\"\n",
            "name = \"X\"\0\n",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(parse(&"#".repeat(MAX_FILE_BYTES + 1)).is_err());
        assert_eq!(parse("name = \"X\"\nfont = \"NotoSansJP-Regular.ttf\"\n").unwrap().font.as_deref(), Some("NotoSansJP-Regular.ttf"));
    }

    #[test]
    fn quoting_goes_there_and_back() {
        for s in ["plain", "a \"quote\"", "two\nlines", "back\\slash", ""] {
            assert_eq!(unquote(&quote(s)).unwrap().0, s);
        }
    }

    /// A Rust string literal's text, starting just after its opening quote.
    fn literal(src: &str) -> Option<String> {
        let mut out = String::new();
        let mut chars = src.chars();
        loop {
            match chars.next()? {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    'u' => {
                        let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    _ => return None,
                },
                c => out.push(c),
            }
        }
    }

    /// The window's source files (this crate) and the command line's (the
    /// Android activity's and the desktop entry's words), as text.
    fn gui_sources() -> Vec<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        let mut dirs = vec![root.join("src"), root.join("../freespeak-cli/src")];
        while let Some(d) = dirs.pop() {
            for entry in std::fs::read_dir(&d).expect("a source folder").flatten() {
                let p = entry.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
                    files.push(p);
                }
            }
        }
        files.sort();
        files.iter().map(|p| std::fs::read_to_string(p).expect("a source file")).collect()
    }

    /// The keys of the counted texts: the "other" form, the second text, of
    /// each call to `tn`. (Written out here, a call would be found itself.)
    fn counted_texts() -> Vec<String> {
        let mut found = std::collections::BTreeSet::new();
        for src in gui_sources() {
            let mut from = 0;
            while let Some(at) = src[from..].find("tn(") {
                let start = from + at;
                from = start + 3;
                if src[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let rest = &src[from..];
                let quotes: Vec<usize> = rest.match_indices('"').map(|(i, _)| i).take(3).collect();
                // A count comes first, then the two texts.
                let before_texts = &rest[..quotes.first().copied().unwrap_or(0)];
                if quotes.len() == 3 && before_texts.contains(',') && !before_texts.contains(['\n', ';']) {
                    if let Some(other) = literal(&rest[quotes[2] + 1..]) {
                        found.insert(other);
                    }
                }
            }
        }
        found.into_iter().collect()
    }

    /// Every text the app asks a translation for: each `t("…")`, `tf!("…", …)`,
    /// text kept with `tk!` and counted text (see `counted_texts`) in the window's source, read from the
    /// files themselves, and the board editor's words.
    fn source_texts() -> Vec<String> {
        let mut found: std::collections::BTreeSet<String> = counted_texts().into_iter().collect();
        // The board editor's words (Home's editor), which it asks the app to translate.
        let board = std::cell::RefCell::new(Vec::new());
        let _ = remedy_ui::board::BoardLabels::default().translated(|w| {
            board.borrow_mut().push(w.to_owned());
            w.to_owned()
        });
        found.extend(board.into_inner());
        for src in gui_sources() {
            for (mark, own_word) in [("t(\"", true), ("tf!(\"", true), ("tk!(\"", true)] {
                let mut from = 0;
                while let Some(at) = src[from..].find(mark) {
                    let start = from + at;
                    from = start + mark.len();
                    let before = src[..start].chars().next_back();
                    if own_word && before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    if let Some(text) = literal(&src[from..]) {
                        found.insert(text);
                    }
                }
            }
        }
        found.into_iter().collect()
    }

    /// The fixed error messages of the engine: every `Error::kind("…")` with
    /// plain words in the core's source, and the errors that are one fixed
    /// sentence. Messages built with values in them are not listed.
    fn engine_texts() -> Vec<String> {
        // Every engine crate, folders included.
        let crates = ["freespeak-proto", "freespeak-core", "freespeak-audio", "freespeak-hostbots", "freespeak-store"];
        let mut files = Vec::new();
        let mut dirs: Vec<std::path::PathBuf> =
            crates.iter().map(|c| Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(c).join("src")).filter(|d| d.is_dir()).collect();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("an engine source folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().and_then(|x| x.to_str()) == Some("rs") {
                    files.push(path);
                }
            }
        }
        files.sort();
        let mut found = std::collections::BTreeSet::new();
        let marks = ["Error::protocol(", "Error::crypto(", "Error::mls(", "Error::invite(", "Error::identity(", "Error::storage(", "write!(f, "];
        // Messages built with values: `Error::protocol(format!("connect {host}: {e}"))`
        // is listed as the pattern "connect {}: {}".
        let pattern_of = |text: &str| -> Option<String> {
            let mut out = String::new();
            let mut chars = text.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '{' if chars.peek() == Some(&'{') => {
                        chars.next();
                        out.push('{');
                    }
                    '}' if chars.peek() == Some(&'}') => {
                        chars.next();
                        out.push('}');
                    }
                    '{' => {
                        for d in chars.by_ref() {
                            if d == '}' {
                                break;
                            }
                        }
                        out.push_str("{}");
                    }
                    _ => out.push(c),
                }
            }
            // At least some words around the values, or it says nothing.
            let words: String = out.replace("{}", "");
            (words.chars().filter(|c| c.is_alphabetic()).count() >= 3).then_some(out)
        };
        for path in files {
            let fixed_only = path.file_name().and_then(|x| x.to_str()) == Some("error.rs");
            let src = std::fs::read_to_string(&path).expect("a source file");
            for mark in marks {
                if (mark == "write!(f, ") != fixed_only {
                    continue;
                }
                let mut from = 0;
                while let Some(at) = src[from..].find(mark) {
                    from += at + mark.len();
                    let rest = src[from..].trim_start();
                    if let Some(fmt) = rest.strip_prefix("format!(").map(str::trim_start).and_then(|r| r.strip_prefix('"')) {
                        if let Some(p) = literal(fmt).and_then(|t| pattern_of(&t)) {
                            found.insert(p);
                        }
                        continue;
                    }
                    let Some(body) = rest.strip_prefix('"') else { continue };
                    let Some(text) = literal(body) else { continue };
                    // Plain words only: nothing with a value in it.
                    let closes = body[..].find('"').map(|i| body[i + 1..].trim_start().starts_with(')')).unwrap_or(false);
                    if closes && !text.contains('{') && text.chars().any(|c| c.is_alphabetic()) {
                        found.insert(text);
                    }
                }
            }
        }
        found.into_iter().collect()
    }

    fn template(texts: &[String]) -> String {
        let mut out = String::from(
            "# freespeak-language 1\n\
             #\n\
             # Every text FreeSpeak can show, in English. To translate FreeSpeak:\n\
             # copy this file to <your language code>.flang, set name and code, and\n\
             # write each translation between the second pair of quotes. A text left\n\
             # empty stays in English. Keep every {} in your translation; to change\n\
             # their order write {0}, {1}. See docs/languages.md.\n\
             #\n\
             # Texts with a count (\"{} members\") take one form per form of your\n\
             # language's plural rule, separated by \" || \": with plural = \"slavic\",\n\
             # \"{} members\" = \"{} участник || {} участника || {} участников\".\n\
             # Rules: one-other (the default), none, zero-one, slavic, polish,\n\
             # czech, arabic.\n\
             #\n\
             # A language written right to left adds direction = \"rtl\".\n\
             #\n\
             # This file is written by a test. Do not edit it by hand.\n\
             name = \"Your language's own name\"\n\
             code = \"xx\"\n\
             plural = \"one-other\"\n\n",
        );
        for text in texts {
            out.push_str(&quote(text));
            out.push_str(" = \"\"\n");
        }
        out.push_str(
            "\n# Errors from the engine: the network, the host, files, encryption.\n\
             # They are shown after a translated kind (\"protocol error: ...\").\n\
             # A {} is where the engine puts a value, such as a path or a\n\
             # number; it is shown as it is, in the place your translation\n\
             # gives it.\n\n",
        );
        let window: std::collections::HashSet<&String> = texts.iter().collect();
        for text in engine_texts().iter().filter(|t| !window.contains(t)) {
            out.push_str(&quote(text));
            out.push_str(" = \"\"\n");
        }
        out
    }

    #[test]
    fn the_template_lists_every_text_the_app_can_show() {
        let texts = source_texts();
        assert!(texts.len() > 300, "only {} texts were found in the source", texts.len());
        let want = template(&texts);
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang/template.flang");
        if std::env::var("FREESPEAK_WRITE_LANG_TEMPLATE").is_ok_and(|v| v == "1") {
            std::fs::write(&path, &want).expect("writing the template");
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(
            have == want,
            "lang/template.flang is out of date. Run the tests once with FREESPEAK_WRITE_LANG_TEMPLATE=1 and commit the file."
        );
        // The template itself is a valid language file that translates nothing.
        assert!(parse(&want).unwrap().text.is_empty());
    }

    #[test]
    fn every_shipped_language_is_valid_and_only_translates_real_texts() {
        let known: std::collections::HashSet<String> = source_texts().into_iter().chain(engine_texts()).collect();
        for (code, text) in SHIPPED {
            let l = parse(text).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(l.code, *code);
            assert!(!l.name.is_empty());
            for english in l.text.keys() {
                assert!(known.contains(english), "{code}: translates a text the app does not have: {english:?}");
            }
        }
    }

    #[test]
    fn an_error_keeps_its_meaning_with_no_language() {
        // English in use: an error reads exactly as the engine wrote it.
        let e = freespeak_core::Error::protocol("truncated frame");
        assert_eq!(error(&e), "protocol error: truncated frame");
        assert_eq!(error(&freespeak_core::Error::Timeout), "timed out");
        assert_eq!(error(&"not an engine error"), "not an engine error");
        // And the engine's fixed messages are found by the template.
        let engine = engine_texts();
        assert!(engine.len() > 100, "only {} engine messages were found", engine.len());
        assert!(engine.iter().any(|t| t == "timed out"));
        // A message with values is listed with a bare `{}` for each one, never
        // with the name of the value in the code.
        assert!(engine.iter().any(|t| t == "connect {}:{}: {}"));
        for t in &engine {
            assert!(t.replace("{}", "").chars().all(|c| c != '{' && c != '}'), "{t:?}");
        }
    }

    #[test]
    fn an_error_with_values_is_translated_around_them() {
        let lang = parse(
            "name = \"Test\"\ncode = \"zz\"\n\"protocol error\" = \"error de protocolo\"\n\"connect {}:{}: {}\" = \"no se pudo conectar a {0}:{1}: {2}\"\n",
        )
        .unwrap();
        let table: Table = lang.text.iter().map(|(k, v)| (k.clone(), &*Box::leak(v.clone().into_boxed_str()))).collect();
        assert_eq!(
            with_values(&table, "connect 10.0.0.2:7420: refused").as_deref(),
            Some("no se pudo conectar a 10.0.0.2:7420: refused")
        );
        assert_eq!(with_values(&table, "something else entirely"), None);
    }

    /// The plural rule a language must name, by its code, and how many forms
    /// a counted text then has.
    fn plural_rule_of(code: &str) -> Option<&'static str> {
        let primary = code.split(['-', '_']).next().unwrap_or(code);
        Some(match primary {
            "ja" | "zh" | "ko" | "vi" | "th" | "id" => "none",
            "en" | "es" | "de" | "it" | "nl" | "sv" => "one-other",
            "fr" | "pt" | "hi" | "bn" => "zero-one",
            "ru" | "uk" | "be" => "slavic",
            "pl" => "polish",
            "cs" | "sk" => "czech",
            "ar" => "arabic",
            _ => return None,
        })
    }

    fn forms_in(rule: &str) -> usize {
        match rule {
            "none" => 1,
            "slavic" | "polish" | "czech" => 3,
            "arabic" => 6,
            _ => 2,
        }
    }

    /// Every `{…}` in a text, as written inside the braces.
    fn braces(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else { break };
            out.push(&after[..close]);
            rest = &after[close + 1..];
        }
        out
    }

    /// The `"English" = "Translation"` lines of a file as written, empty and
    /// broken ones included, which `parse` would leave out.
    fn raw_entries(text: &str) -> Vec<(String, String)> {
        text.lines()
            .map(str::trim)
            .filter(|l| l.starts_with('"'))
            .map(|l| {
                let (english, rest) = unquote(l).expect("an entry's English");
                let rest = rest.trim_start().strip_prefix('=').expect("an entry's =");
                (english, unquote(rest).expect("an entry's translation").0)
            })
            .collect()
    }

    #[test]
    fn every_language_file_is_complete_and_keeps_every_value() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
        let template = std::fs::read_to_string(root.join("template.flang")).expect("the template");
        let keys: Vec<String> = raw_entries(&template).into_iter().map(|(k, _)| k).collect();
        let key_set: std::collections::HashSet<&String> = keys.iter().collect();
        let counted: std::collections::HashSet<String> = counted_texts().into_iter().collect();
        assert!(!counted.is_empty(), "no counted texts were found in the source");
        let mut files: Vec<_> = std::fs::read_dir(&root)
            .expect("the lang folder")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("flang") && p.file_stem() != Some("template".as_ref()))
            .collect();
        files.sort();
        assert!(files.len() >= 10, "only {} languages in lang/", files.len());
        let mut problems = Vec::new();
        for path in &files {
            let code = path.file_stem().and_then(|s| s.to_str()).expect("a file name").to_owned();
            let text = std::fs::read_to_string(path).expect("a language file");
            let lang = match parse(&text) {
                Ok(l) => l,
                Err(e) => {
                    problems.push(format!("{code}: does not parse: {e}"));
                    continue;
                }
            };
            let mut say = |what: String| problems.push(format!("{code}: {what}"));
            if lang.code != code {
                say(format!("code is {:?}, the file is named {code}", lang.code));
            }
            if !SHIPPED.iter().any(|(c, _)| *c == code) {
                say("is in lang/ but not in SHIPPED".into());
            }
            if lang.rtl != code_is_rtl(&code) {
                say(format!("direction should be {}", if code_is_rtl(&code) { "rtl" } else { "ltr" }));
            }
            let rule = lang.plural.as_deref().unwrap_or("one-other");
            match plural_rule_of(&code) {
                Some(want) if want != rule => say(format!("plural is {rule:?}, the language counts as {want:?}")),
                None => say("no known plural rule for this language; add it to plural_rule_of".into()),
                _ => {}
            }
            let raw = raw_entries(&text);
            let mut seen = std::collections::HashSet::new();
            for (english, theirs) in &raw {
                if !seen.insert(english) {
                    say(format!("lists {english:?} twice"));
                }
                if !key_set.contains(english) {
                    say(format!("unknown text {english:?}"));
                    continue;
                }
                if theirs.is_empty() {
                    say(format!("leaves {english:?} empty"));
                    continue;
                }
                let forms: Vec<&str> = theirs.split(FORMS).collect();
                let want_forms = if counted.contains(english) { forms_in(rule) } else { 1 };
                if forms.len() != want_forms {
                    say(format!("{english:?} has {} forms, {rule:?} needs {want_forms}", forms.len()));
                }
                let english_braces = braces(english);
                for form in forms {
                    let theirs_braces = braces(form);
                    let numbered = theirs_braces.iter().any(|b| !b.is_empty());
                    let plain = theirs_braces.iter().any(|b| b.is_empty());
                    let same = if numbered && english_braces.iter().all(|b| b.is_empty()) {
                        // Reordered: {0}…{n-1}, each once, and nothing else.
                        let mut got: Vec<&str> = theirs_braces.clone();
                        got.sort_unstable();
                        let mut want: Vec<String> = (0..english_braces.len()).map(|i| i.to_string()).collect();
                        want.sort_unstable();
                        !plain && got == want.iter().map(String::as_str).collect::<Vec<_>>()
                    } else {
                        theirs_braces == english_braces
                    };
                    if !same {
                        say(format!("{english:?}: the values in {form:?} do not match the English"));
                    }
                }
            }
            for key in &keys {
                if !seen.contains(key) {
                    say(format!("is missing {key:?}"));
                }
            }
        }
        assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    }

    #[test]
    fn counted_texts_are_not_patterns_for_errors() {
        let lang = parse(
            "name = \"Test\"\ncode = \"zz\"\nplural = \"one-other\"\n\"{} bytes\" = \"{} byte || {} bytes\"\n",
        )
        .unwrap();
        let table: Table = lang.text.iter().map(|(k, v)| (k.clone(), &*Box::leak(v.clone().into_boxed_str()))).collect();
        assert_eq!(with_values(&table, "file larger than 64 bytes"), None, "never every form at once");
    }

    #[test]
    fn a_missing_language_falls_back_to_english() {
        let nowhere = Path::new("/no/such/freespeak-langs");
        assert!(set(nowhere, "zz-none").is_err());
        assert_eq!(t("Send"), "Send");
        assert!(set(nowhere, "en").is_ok());
        assert!(set(nowhere, "../../etc/passwd").is_err());
        let listed = offers(nowhere);
        assert_eq!(listed[0], Offer { code: "en".into(), name: "English".into() });
        assert_eq!(listed.len(), 1 + SHIPPED.len());
    }
}
