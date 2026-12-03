//! Show the real destination of a link, and warn on punycode or lookalikes.
//!
//! Used for links from bots and from people this device does not already
//! know. The goal is that a user always sees the actual domain they will
//! open, not a lookalike or a hidden `xn--` label.

use crate::links::normalize_url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCheck {
    pub url: String,
    /// Host shown to the user (Unicode if a punycode label was decoded).
    pub display_host: String,
    /// ASCII / ACE host as it appears on the wire.
    pub ascii_host: String,
    /// Approximate registrable domain (`example.com`).
    pub registrable: String,
    pub punycode: bool,
    pub mixed_script: bool,
    pub lookalike: bool,
    pub warning: Option<String>,
}

impl LinkCheck {
    pub fn needs_warning(&self) -> bool {
        self.warning.is_some()
    }
}

pub fn inspect_url(url: &str) -> Option<LinkCheck> {
    let url = normalize_url(url)?;
    let host = host_of(&url)?;
    let ascii_host = host.trim_end_matches('.').to_ascii_lowercase();
    let mut punycode = false;
    let mut labels = Vec::new();
    for label in ascii_host.split('.') {
        if let Some(decoded) = decode_punycode_label(label) {
            punycode = true;
            labels.push(decoded);
        } else {
            labels.push(label.to_string());
        }
    }
    let display_host = labels.join(".");
    let mixed_script = labels.iter().any(|l| is_mixed_script(l));
    let lookalike = mixed_script || labels.iter().any(|l| has_confusable(l));
    let registrable = registrable_domain(&display_host);
    let mut warning = None;
    if punycode {
        warning = Some(format!(
            "This link uses a special-letter domain. It goes to {registrable} (encoded as {ascii_host})."
        ));
    } else if !display_host.is_ascii() {
        // A whole label in another script can copy Latin letters with none of
        // the lists below knowing it (Cherokee, Lisu): any such domain asks.
        warning = Some(format!("This link uses a special-letter domain. It goes to {registrable}."));
    } else if lookalike || mixed_script {
        warning = Some(format!(
            "This domain mixes letter styles that can look like a well-known site. It goes to {registrable}."
        ));
    }
    Some(LinkCheck {
        url,
        display_host,
        ascii_host,
        registrable,
        punycode,
        mixed_script,
        lookalike,
        warning,
    })
}

/// Whether opening `url` should ask first. `label` is the text the link was
/// shown as, when that was not the address itself. Fails closed: an address
/// this module cannot read is asked about, as is a link that reads as
/// something other than where it goes.
pub fn needs_confirm(url: &str, label: Option<&str>) -> bool {
    match inspect_url(url) {
        None => true,
        Some(c) => c.needs_warning() || label.is_some_and(|l| l.trim() != url.trim()),
    }
}

pub fn inspect_text(text: &str) -> Vec<LinkCheck> {
    crate::links::find_urls(text)
        .into_iter()
        .filter_map(|u| inspect_url(&u))
        .collect()
}

fn host_of(url: &str) -> Option<String> {
    let rest = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url);
    // The host ends at the first of these, exactly as a browser reads it.
    let rest = rest.split(['/', '?', '#', '\\']).next().unwrap_or(rest);
    let hostport = if rest.starts_with('[') {
        return rest
            .split_once(']')
            .map(|(h, _)| h.trim_start_matches('[').to_string());
    } else {
        rest.split('@').next_back().unwrap_or(rest)
    };
    let host = hostport.rsplit_once(':').map(|(h, p)| {
        if p.chars().all(|c| c.is_ascii_digit()) { h } else { hostport }
    }).unwrap_or(hostport);
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

fn registrable_domain(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else {
        host.to_string()
    }
}

/// Decode one `xn--` label. Returns `None` if the label is not punycode.
fn decode_punycode_label(label: &str) -> Option<String> {
    let rest = label.strip_prefix("xn--")?;
    decode_punycode(rest)
}

// RFC 3492, bootstring parameters for punycode.
fn decode_punycode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    const INITIAL_BIAS: u32 = 72;
    const INITIAL_N: u32 = 128;

    let mut n = INITIAL_N;
    let mut i = 0u32;
    let mut bias = INITIAL_BIAS;
    let mut output: Vec<u32> = Vec::new();

    let (basic, rest) = match input.rfind('-') {
        Some(pos) => {
            let basic = &input[..pos];
            if !basic.bytes().all(|b| b.is_ascii()) {
                return None;
            }
            (&input[..pos], &input[pos + 1..])
        }
        None => ("", input),
    };
    for b in basic.bytes() {
        output.push(b as u32);
    }
    let mut in_chars = rest.chars().peekable();
    while in_chars.peek().is_some() {
        let old_i = i;
        let mut w = 1u32;
        let mut k = BASE;
        loop {
            let c = in_chars.next()?;
            let digit = match c {
                'a'..='z' => c as u32 - 'a' as u32,
                'A'..='Z' => c as u32 - 'A' as u32,
                '0'..='9' => c as u32 - '0' as u32 + 26,
                _ => return None,
            };
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = if k <= bias {
                TMIN
            } else if k >= bias + TMAX {
                TMAX
            } else {
                k - bias
            };
            if digit < t {
                break;
            }
            w = w.checked_mul(BASE - t)?;
            k += BASE;
        }
        let out_len = (output.len() as u32) + 1;
        bias = adapt(i - old_i, out_len, old_i == 0, DAMP, SKEW, BASE, TMIN, TMAX);
        n = n.checked_add(i / out_len)?;
        i %= out_len;
        output.insert(i as usize, n);
        i += 1;
    }
    let s: Option<String> = output.into_iter().map(char::from_u32).collect();
    s.filter(|s| !s.is_empty())
}

#[allow(clippy::too_many_arguments)]
fn adapt(mut delta: u32, num_points: u32, first: bool, damp: u32, skew: u32, base: u32, tmin: u32, tmax: u32) -> u32 {
    delta = if first { delta / damp } else { delta / 2 };
    delta += delta / num_points;
    let mut k = 0u32;
    while delta > ((base - tmin) * tmax) / 2 {
        delta /= base - tmin;
        k += base;
    }
    k + ((base - tmin + 1) * delta) / (delta + skew)
}

fn is_mixed_script(label: &str) -> bool {
    let mut scripts = 0u8;
    for c in label.chars() {
        if c.is_ascii_alphabetic() {
            scripts |= 1;
        } else if is_cyrillic(c) {
            scripts |= 2;
        } else if is_greek(c) {
            scripts |= 4;
        } else if !c.is_ascii() && c.is_alphabetic() {
            scripts |= 8;
        }
    }
    scripts.count_ones() > 1
}

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}' | '\u{0500}'..='\u{052F}')
}
fn is_greek(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{03FF}')
}

/// Common confusable letters used in lookalike domains (Cyrillic/Greek vs Latin).
fn has_confusable(label: &str) -> bool {
    const CONF: &[char] = &[
        'а', 'е', 'о', 'р', 'с', 'у', 'х', 'і', 'ј', 'ԛ', 'ѕ', 'һ', 'ѵ', // cyr
        'Α', 'Β', 'Ε', 'Ζ', 'Η', 'Ι', 'Κ', 'Μ', 'Ν', 'Ο', 'Ρ', 'Τ', 'Υ', 'Χ',
        'ο', 'ν', 'ι', 'κ', 'τ', 'χ', 'η', 'ρ',
    ];
    let lower: String = label.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    // A purely non-ASCII label of confusable chars, or mixed, is a lookalike.
    if label.chars().any(|c| CONF.contains(&c) || CONF.contains(&c.to_lowercase().next().unwrap_or(c))) {
        return true;
    }
    let _ = lower;
    false
}

/// Mark a file saved from chat as one that came from the internet, so the
/// system checks it before it runs or opens (on Windows, SmartScreen and
/// Office Protected View read this mark). Best effort: a file system with
/// no room for the mark leaves the file as it is. Nothing to do elsewhere.
pub fn mark_from_internet(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(std::path::PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Dangerous attachment names. Blocked when the sender is a bot; warned
/// for everyone else by default.
pub fn is_executable_name(name: &str) -> bool {
    let name = name.trim();
    // Windows executes the name before a colon (alternate data stream).
    let name = name.split(':').next().unwrap_or(name);
    let name = name.trim_end_matches(['.', ' ']).trim().to_ascii_lowercase();
    let ext = name.rsplit('.').next().unwrap_or("");
    matches!(
        ext,
        "exe" | "bat" | "cmd" | "com" | "scr" | "msi" | "msp" | "pif" | "cpl"
            | "jar" | "js" | "jse" | "vbs" | "vbe" | "ws" | "wsf" | "wsh" | "ps1"
            | "psd1" | "psm1" | "dll" | "sys" | "drv" | "hta" | "lnk" | "iso"
            | "img" | "reg" | "apk" | "dex" | "so" | "dylib" | "action" | "app"
            | "command" | "msc" | "gadget" | "application" | "mst" | "inf"
            | "sh" | "bash" | "zsh" | "csh" | "ksh" | "run" | "bin" | "elf"
            | "dmg" | "pkg" | "deb" | "rpm"
            // Shortcuts and settings files that point at a program or run one.
            | "url" | "scf" | "settingcontent-ms" | "library-ms" | "search-ms"
            // Help, installer and package formats that run code when opened.
            | "chm" | "msix" | "msixbundle" | "appx" | "appxbundle" | "appinstaller"
            | "vhd" | "vhdx" | "cab" | "xll" | "xlam" | "ppam"
            // Script components and scripts with a registered interpreter.
            | "wsc" | "sct" | "ps1xml" | "psc1" | "py" | "pyw" | "pyz" | "pl" | "rb"
            | "appimage" | "desktop"
            // Remote sessions, web shortcuts, controls and archives that open as pages or programs.
            | "rdp" | "appref-ms" | "website" | "searchconnector-ms" | "diagcab" | "ocx"
            | "jnlp" | "xbap" | "mht" | "mhtml" | "hlp" | "theme" | "themepack"
            | "deskthemepack" | "mde" | "ade" | "adp" | "accde"
            // More formats that run code. Web pages (html, svg) are not here: bots and game
            // packs send them for real, and received files carry the internet mark, so a
            // browser opens them with a downloaded page's limits.
            | "one" | "wsb" | "iqy" | "slk" | "docm" | "xlsm" | "terminal" | "scpt" | "workflow"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_real_domain() {
        let c = inspect_url("https://maps.example.com/x?q=1").unwrap();
        assert_eq!(c.registrable, "example.com");
        assert_eq!(c.display_host, "maps.example.com");
        assert!(!c.needs_warning());
    }

    #[test]
    fn punycode_is_decoded_and_warned() {
        // xn--p1ai is Russia's .рф TLD; example: "пример.xn--p1ai" might be long.
        // Use the well-known "bücher.de" -> xn--bcher-kva.de
        let c = inspect_url("https://xn--bcher-kva.de/path").unwrap();
        assert!(c.punycode, "{c:?}");
        assert!(c.display_host.contains('ü') || c.display_host.contains("bücher"), "{}", c.display_host);
        assert!(c.needs_warning());
        assert!(c.warning.as_ref().unwrap().contains("xn--bcher-kva.de"));
    }

    #[test]
    fn cyrillic_lookalike_is_warned() {
        // Cyrillic 'а' (U+0430) in place of Latin 'a'
        let c = inspect_url("https://pаypal.com/login").unwrap();
        assert!(c.lookalike || c.mixed_script, "{c:?}");
        assert!(c.needs_warning());
        assert!(c.registrable.contains("ypal") || c.display_host.contains("ypal"));
    }

    #[test]
    fn links_that_cannot_be_read_or_read_as_elsewhere_ask_first() {
        assert!(!needs_confirm("https://example.org/a", None));
        assert!(!needs_confirm("https://example.org/a", Some("https://example.org/a")));
        // Addresses the checker refuses are not waved through.
        for odd in ["https://accounts.google.com@evil.example/", "https://xn--pple-43d.com:/", "https://example.org/\u{202E}fdp.exe"] {
            assert!(needs_confirm(odd, None), "{odd}");
        }
        // A label naming one site over a link to another.
        assert!(needs_confirm("https://evil.example/", Some("https://paypal.com")));
        assert!(needs_confirm("https://evil.example/", Some("Pay here")));
        assert!(needs_confirm("https://xn--bcher-kva.de/", None));
    }

    #[test]
    fn a_domain_all_in_another_script_asks_first() {
        // Cherokee and Lisu letters that look like Latin ones, with no Latin beside them.
        for url in ["https://\u{13A2}\u{13AA}\u{13DA}.com/", "https://\u{A4D1}\u{A4EE}\u{A4E2}.com/"] {
            let c = inspect_url(url).unwrap_or_else(|| panic!("{url} did not read"));
            assert!(!c.mixed_script && !c.punycode, "{c:?}");
            assert!(c.needs_warning() && needs_confirm(url, None), "{url} opened on one click");
        }
        assert!(!needs_confirm("https://example.com/", None));
    }

    #[test]
    fn executables_are_detected() {
        assert!(is_executable_name("Setup.EXE"));
        assert!(is_executable_name("photo.jpg.exe"));
        assert!(is_executable_name("evil.ps1"));
        for name in ["help.chm", "go.url", "app.msix", "disk.vhdx", "x.settingcontent-ms", "run.py", "Tool.AppImage",
            "work.rdp", "app.appref-ms", "site.website", "x.searchconnector-ms", "fix.diagcab", "ctl.ocx", "app.jnlp",
            "app.xbap", "page.mht", "page.mhtml", "old.hlp", "dark.theme", "pack.themepack", "pack.deskthemepack",
            "db.mde", "db.ade", "db.adp", "db.accde", "notes.one",
            "box.wsb", "q.iqy", "s.slk", "doc.docm", "book.xlsm", "x.terminal", "x.scpt", "x.workflow"] {
            assert!(is_executable_name(name), "{name}");
        }
        assert!(!is_executable_name("photo.jpg"));
        assert!(!is_executable_name("notes.txt"));
        // Web pages are warned about by the internet mark, not blocked: bots and packs send them.
        assert!(!is_executable_name("report.html"));
        assert!(!is_executable_name("art.svg"));
        assert!(is_executable_name("evil.exe."));
        assert!(is_executable_name("evil.exe "));
        assert!(is_executable_name("evil.exe:stream"));
        assert!(is_executable_name("photo.jpg.exe."));
        assert!(!is_executable_name("notes.txt:evil.exe"));
    }
}
