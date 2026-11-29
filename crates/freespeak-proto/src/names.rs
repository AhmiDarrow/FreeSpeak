//! In-house display-name generator: family-friendly adjective + noun.
//!
//! Names are generated locally from a caller-supplied seed (or the device
//! CSPRNG). They are never derived from hostnames, usernames, OS identifiers,
//! or other machine data. When two people in one space share a name, a short
//! numeric suffix may be shown in that space's roster and chat so they can be
//! told apart. The suffix is display-only: it is never written into settings,
//! the friends list, or the published profile, and it disappears once the
//! duplicate leaves.

use crate::error::Result;
use crate::identity;

/// Family-friendly adjectives, bundled in-tree. Do not pull lists from the
/// network or from the OS.
pub const ADJECTIVES: &[&str] = &[
    "Amber", "Brave", "Bright", "Bubbly", "Calm", "Clever", "Cozy", "Crisp", "Dapper", "Daring",
    "Eager", "Electric", "Fancy", "Fuzzy", "Gentle", "Giddy", "Golden", "Happy", "Humble", "Icy",
    "Jazzy", "Jolly", "Keen", "Kind", "Lemon", "Lively", "Lucky", "Maple", "Merry", "Mighty",
    "Misty", "Neon", "Nifty", "Nimble", "Noble", "Olive", "Peppy", "Plucky", "Polar", "Quick",
    "Quiet", "Rapid", "Rusty", "Silly", "Silver", "Sleepy", "Sunny", "Swift", "Tidy", "Tiny",
    "Turbo", "Ultra", "Velvet", "Vivid", "Wacky", "Witty", "Wobbly", "Zesty",
];

/// Family-friendly animals and objects.
pub const NOUNS: &[&str] = &[
    "Acorn",
    "Badger",
    "Balloon",
    "Biscuit",
    "Cactus",
    "Cloud",
    "Comet",
    "Donut",
    "Eagle",
    "Fern",
    "Gopher",
    "Guitar",
    "Hamster",
    "Hedgehog",
    "Igloo",
    "Jellybean",
    "Kettle",
    "Kiwi",
    "Lantern",
    "Llama",
    "Moose",
    "Muffin",
    "Noodle",
    "Nugget",
    "Octopus",
    "Otter",
    "Owl",
    "Panda",
    "Peach",
    "Penguin",
    "Pickle",
    "Quilt",
    "Raccoon",
    "Robot",
    "Seashell",
    "Sprout",
    "Teapot",
    "Turtle",
    "Umbrella",
    "Unicorn",
    "Violin",
    "Waffle",
    "Walrus",
    "Willow",
    "Yam",
    "Zeppelin",
    "Zucchini",
];

/// Build `Adjective Noun` from an arbitrary seed. Same seed always yields the
/// same base name. The seed must not be an OS or device identifier; callers
/// should pass CSPRNG bytes or a key fingerprint the user already owns.
pub fn name_from_seed(seed: &[u8]) -> String {
    let hash = identity::sha256(seed).unwrap_or([0u8; 32]);
    let adj = u32::from_be_bytes(hash[0..4].try_into().unwrap()) as usize % ADJECTIVES.len();
    let noun = u32::from_be_bytes(hash[4..8].try_into().unwrap()) as usize % NOUNS.len();
    format!("{} {}", ADJECTIVES[adj], NOUNS[noun])
}

/// A fresh name from the local CSPRNG. This is the usual "reroll" path.
pub fn generate_name() -> Result<String> {
    let seed = identity::random_bytes::<16>()?;
    Ok(name_from_seed(&seed))
}

/// If `name` is already taken (case-insensitive) in `taken`, append a short
/// number starting at 2 (`Sleepy Walrus 2`, then 3, …). Prefer
/// [`view_labels`] for on-screen names: this helper does not know about
/// leaves and must not be used to rewrite a stored or published profile.
pub fn disambiguate(name: &str, taken: &[String]) -> String {
    let used = |candidate: &str| {
        taken
            .iter()
            .any(|t| t.trim().eq_ignore_ascii_case(candidate.trim()))
    };
    let base = name.trim();
    if base.is_empty() {
        return disambiguate("Sleepy Walrus", taken);
    }
    if !used(base) {
        return base.to_string();
    }
    for n in 2u32..10_000 {
        let candidate = format!("{base} {n}");
        if !used(&candidate) {
            return candidate;
        }
    }
    format!("{base} 9999")
}

/// One form for names that look alike on screen: case folded, letters from
/// other scripts that look Latin mapped to it, full-width letters to their
/// usual width, and the usual digit and letter-pair stand-ins joined. Far
/// from every confusable character, but the common ones; one that groups two
/// names too eagerly only costs a suffix.
pub fn look_alike_key(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            // Full-width forms of ASCII.
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            // Cyrillic.
            'а' => 'a', 'в' => 'b', 'е' | 'ё' => 'e', 'к' => 'k', 'м' => 'm', 'н' => 'h', 'о' => 'o',
            'р' => 'p', 'с' => 'c', 'т' => 't', 'у' => 'y', 'х' => 'x', 'і' | 'ї' => 'i', 'ј' => 'j',
            'ѕ' => 's', 'ԁ' => 'd', 'ӏ' => 'l', 'ԛ' => 'q', 'ԝ' => 'w', 'ь' => 'b',
            // Greek.
            'α' => 'a', 'β' => 'b', 'ε' => 'e', 'η' => 'n', 'ι' => 'i', 'κ' => 'k', 'ν' => 'v',
            'ο' => 'o', 'ρ' => 'p', 'τ' => 't', 'υ' => 'u', 'χ' => 'x', 'ω' => 'w', 'γ' => 'y',
            other => other,
        };
        // Stand-ins that read as the same letter.
        let c = match c {
            '0' => 'o',
            '1' | 'i' | '|' | '!' => 'l',
            other => other,
        };
        s.push(c);
    }
    s.replace("rn", "m").replace("vv", "w")
}

/// Per-space, display-only labels for a roster. Members keep their real
/// stored name; when several share one (case-insensitive), the lowest leaf
/// stays unsuffixed and later leaves get ` 2`, ` 3`, …. Recompute whenever
/// membership changes so a suffix goes away when the duplicate leaves.
pub fn view_labels<'a, I>(members: I) -> std::collections::HashMap<u32, String>
where
    I: IntoIterator<Item = (u32, &'a str)>,
{
    let mut list: Vec<(u32, &str)> = members.into_iter().collect();
    list.sort_by_key(|(leaf, _)| *leaf);
    view_labels_in_order(list)
}

/// [`view_labels`], but the one that comes first in `members` keeps the
/// plain name rather than the lowest leaf. Given members in the order they
/// were first seen, a newcomer handed a freed lower leaf cannot take a name
/// from someone who was there first.
pub fn view_labels_in_order<'a, I>(members: I) -> std::collections::HashMap<u32, String>
where
    I: IntoIterator<Item = (u32, &'a str)>,
{
    use std::collections::HashMap;
    let list: Vec<(u32, String)> = members
        .into_iter()
        .map(|(leaf, name)| (leaf, name.to_string()))
        .collect();
    // Each group keeps the order the members came in.
    let mut groups: HashMap<String, Vec<(u32, String)>> = HashMap::new();
    for (leaf, name) in &list {
        // Names that look the same are the same here, so "Аlice" with a
        // Cyrillic А is told apart from "Alice" by its suffix.
        let key = look_alike_key(name.trim());
        groups
            .entry(key)
            .or_default()
            .push((*leaf, name.trim().to_string()));
    }
    let mut out = HashMap::with_capacity(list.len());
    for group in groups.values() {
        if group.len() == 1 {
            let (leaf, name) = &group[0];
            out.insert(*leaf, name.clone());
            continue;
        }
        for (i, (leaf, name)) in group.iter().enumerate() {
            if i == 0 {
                out.insert(*leaf, name.clone());
            } else {
                out.insert(*leaf, format!("{} {}", name, i + 1));
            }
        }
    }
    out
}

/// True if this looks like a generator name (two bundled words, optional
/// numeric suffix) rather than a user-chosen custom string. Used only to
/// decide whether a reroll should replace the current name automatically.
pub fn is_generated_name(name: &str) -> bool {
    let mut parts = name.split_whitespace();
    let Some(adj) = parts.next() else {
        return false;
    };
    let Some(noun) = parts.next() else {
        return false;
    };
    let rest = parts.next();
    if !ADJECTIVES.iter().any(|a| a.eq_ignore_ascii_case(adj)) {
        return false;
    }
    if !NOUNS.iter().any(|n| n.eq_ignore_ascii_case(noun)) {
        return false;
    }
    match rest {
        None => true,
        Some(s) => s.chars().all(|c| c.is_ascii_digit()) && parts.next().is_none(),
    }
}

/// Compact lowercase hex key for a fingerprint string (spaces/colons ignored).
pub fn fingerprint_key(fingerprint: &str) -> String {
    fingerprint
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Load a fingerprint -> display-name book from a local text file.
pub fn load_book(path: &std::path::Path) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = fingerprint_key(k);
            let v = v.trim().to_string();
            if !k.is_empty() && !v.is_empty() {
                map.insert(k, v);
            }
        }
    }
    map
}

pub fn save_book(
    path: &std::path::Path,
    book: &std::collections::HashMap<String, String>,
) -> Result<()> {
    let mut lines = String::from("# fingerprint=display name; local cache only\n");
    let mut keys: Vec<_> = book.keys().cloned().collect();
    keys.sort();
    for k in keys {
        if let Some(v) = book.get(&k) {
            lines.push_str(&format!("{k}={}\n", v.replace('\n', " ")));
        }
    }
    crate::storage::atomic_write(path, lines.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_is_deterministic_and_two_words() {
        let a = name_from_seed(b"seed-one");
        let b = name_from_seed(b"seed-one");
        let c = name_from_seed(b"seed-two");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.split_whitespace().count(), 2, "{a}");
        let mut parts = a.split_whitespace();
        let adj = parts.next().unwrap();
        let noun = parts.next().unwrap();
        assert!(ADJECTIVES.contains(&adj), "{adj}");
        assert!(NOUNS.contains(&noun), "{noun}");
    }

    #[test]
    fn lists_are_family_friendly_and_unique() {
        use std::collections::HashSet;
        assert!(ADJECTIVES.len() >= 40);
        assert!(NOUNS.len() >= 40);
        let adj: HashSet<_> = ADJECTIVES.iter().copied().collect();
        let nouns: HashSet<_> = NOUNS.iter().copied().collect();
        assert_eq!(adj.len(), ADJECTIVES.len());
        assert_eq!(nouns.len(), NOUNS.len());
        for w in ADJECTIVES.iter().chain(NOUNS.iter()) {
            assert!(!w.is_empty());
            assert!(w.chars().all(|c| c.is_ascii_alphabetic()), "{w}");
            // Bundled words are Capitalized single tokens, no slang markers.
            assert!(w.starts_with(|c: char| c.is_ascii_uppercase()), "{w}");
        }
    }

    #[test]
    fn disambiguate_appends_short_number() {
        let taken = vec!["Sleepy Walrus".into(), "Sleepy Walrus 2".into()];
        assert_eq!(disambiguate("Sleepy Walrus", &taken), "Sleepy Walrus 3");
        assert_eq!(disambiguate("Turbo Pickle", &taken), "Turbo Pickle");
    }

    #[test]
    fn view_labels_are_display_only_and_clear_when_duplicate_leaves() {
        let two = view_labels([(1, "Joe"), (7, "Joe"), (3, "Ada")]);
        assert_eq!(two.get(&1).map(String::as_str), Some("Joe"));
        assert_eq!(two.get(&7).map(String::as_str), Some("Joe 2"));
        assert_eq!(two.get(&3).map(String::as_str), Some("Ada"));
        // The leftover "Joe" drops the suffix once the other Joe is gone.
        let one = view_labels([(7, "Joe"), (3, "Ada")]);
        assert_eq!(one.get(&7).map(String::as_str), Some("Joe"));
        assert_eq!(one.get(&3).map(String::as_str), Some("Ada"));
    }

    #[test]
    fn view_labels_group_case_insensitively_and_keep_each_spelling() {
        let labels = view_labels([(9, " joe "), (2, "JOE"), (5, "Ada")]);
        assert_eq!(labels.get(&2).map(String::as_str), Some("JOE"));
        assert_eq!(labels.get(&9).map(String::as_str), Some("joe 2"));
        assert_eq!(labels.get(&5).map(String::as_str), Some("Ada"));
    }

    #[test]
    fn whoever_was_here_first_keeps_the_plain_name() {
        // Alice on leaf 5 was here first; a newcomer named Alice was given
        // the freed leaf 2.
        let labels = view_labels_in_order([(5, "Alice"), (2, "Alice")]);
        assert_eq!(labels[&5], "Alice");
        assert_eq!(labels[&2], "Alice 2");
    }

    #[test]
    fn names_that_only_look_the_same_are_told_apart() {
        // A Cyrillic А, full-width letters, and a stand-in digit.
        let labels = view_labels([(1, "Alice"), (2, "\u{0410}lice"), (3, "ＡＬＩＣＥ"), (4, "A1ice"), (5, "Bob")]);
        assert_eq!(labels.get(&1).map(String::as_str), Some("Alice"));
        for leaf in 2..=4 {
            assert!(labels[&leaf].ends_with(char::is_numeric), "leaf {leaf} looks like Alice: {}", labels[&leaf]);
        }
        assert_eq!(labels.get(&5).map(String::as_str), Some("Bob"));
        assert_eq!(look_alike_key("m\u{03BF}dern"), look_alike_key("modem"));
    }

    #[test]
    fn reroll_uses_csprng_not_machine_identity() {
        let mut names = std::collections::HashSet::new();
        for _ in 0..16 {
            names.insert(generate_name().unwrap());
        }
        // 16 rolls from a 2k+ name space should not all collide.
        assert!(names.len() >= 8, "rerolls were not diverse: {names:?}");
        // Must not incorporate hostname or username.
        let host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_default();
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        for n in &names {
            if !host.is_empty() && host.len() > 2 {
                assert!(
                    !n.to_ascii_lowercase().contains(&host.to_ascii_lowercase()),
                    "{n} leaked hostname"
                );
            }
            if !user.is_empty() && user.len() > 2 && !user.eq_ignore_ascii_case("user") {
                assert!(
                    !n.to_ascii_lowercase().contains(&user.to_ascii_lowercase()),
                    "{n} leaked username"
                );
            }
        }
    }

    #[test]
    fn generated_name_detection() {
        assert!(is_generated_name("Sleepy Walrus"));
        assert!(is_generated_name("sleepy walrus 2"));
        assert!(!is_generated_name("Joe"));
        assert!(!is_generated_name("Sleepy"));
        assert!(!is_generated_name("Sleepy Walrus Extra"));
    }
}

/// Characters that change how neighbouring text is drawn without showing
/// anything themselves: direction overrides, zero-width marks, soft hyphens.
/// A name carrying them can be made to look like someone else's.
pub fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202F}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

/// A display name another member may set: something visible, within the
/// length limit, with nothing invisible in it.
pub fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= crate::protocol::MAX_DISPLAY_NAME_BYTES
        && !name.chars().any(invisible)
        && name.chars().any(|c| !c.is_whitespace())
}

/// Words that make a name read as the hub's staff or the app itself.
const STAFF_WORDS: &[&str] = &["host", "admin", "administrator", "moderator", "mod", "owner", "staff", "freespeak", "system"];

/// True when `name` reads as a role or the app ("Host", "ADM1N", "FreeSpeak
/// System"), so only someone who holds such a role may use it.
pub fn claims_staff(name: &str) -> bool {
    let is_word = |w: &str| STAFF_WORDS.iter().any(|s| look_alike_key(s) == look_alike_key(w));
    let squashed: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    is_word(&squashed) || name.split(|c: char| !c.is_alphanumeric()).any(is_word)
}

/// A name from a signed credential, made safe to show: invisible characters
/// dropped, whitespace runs collapsed, cut to the display limit.
pub fn display_safe(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars().filter(|c| !invisible(*c)) {
        if c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        if out.len() + c.len_utf8() > crate::protocol::MAX_DISPLAY_NAME_BYTES {
            break;
        }
        out.push(c);
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}

/// Text for a terminal: control characters would let a message redraw the
/// screen or fake another line, so they are shown as a visible mark.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') { '\u{FFFD}' } else { c })
        .collect()
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    #[test]
    fn names_with_invisible_characters_are_refused() {
        assert!(name_ok("Alice"));
        assert!(name_ok("Zo\u{00EB} K."));
        for bad in ["", "   ", "Alice\u{200B}", "\u{202E}ecilA", "A\nB", "Al\u{00AD}ice", "\u{3164}"] {
            assert!(!name_ok(bad), "{bad:?}");
        }
        assert!(!name_ok(&"x".repeat(crate::protocol::MAX_DISPLAY_NAME_BYTES + 1)));
    }

    #[test]
    fn credential_names_are_cleaned_for_display() {
        assert_eq!(display_safe("  Alice \u{200B}\n  Host  "), "Alice Host");
        assert_eq!(display_safe("\u{202E}\u{200B}"), "?");
        assert!(display_safe(&"y".repeat(500)).len() <= crate::protocol::MAX_DISPLAY_NAME_BYTES);
        assert_eq!(printable("hi\u{1B}[2Jthere\r"), "hi\u{FFFD}[2Jthere\u{FFFD}");
    }

    #[test]
    fn names_that_read_as_staff_are_spotted() {
        for staff in ["Host", "ADM1N", "the moderator", "FreeSpeak", "System", "H\u{043E}st", "A d m i n", "Owner!"] {
            assert!(claims_staff(staff), "{staff}");
        }
        for fine in ["Alice", "Hostess", "Modern Dan", "Sleepy Walrus", "Freya"] {
            assert!(!claims_staff(fine), "{fine}");
        }
    }
}
