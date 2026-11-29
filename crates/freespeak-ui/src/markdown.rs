//! A small, strict Markdown reader for chat messages and the built-in guide.
//!
//! Inline: **bold**, *italic* or _italic_, ~~strike~~, `code` and ||spoiler||,
//! plus [text](target) links in the guide. Blocks (guide only): `#` to `###`
//! headings, paragraphs, `- ` and `1. ` lists, ``` fences and `> ` notes.
//!
//! Nothing here allocates per character more than once, nothing recurses on
//! input, and a marker without its closing partner is plain text, so any
//! string a peer sends renders as something sensible and never panics.


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub spoiler: bool,
}

/// Picks the switch in a [`Style`] that a marker turns on and off.
type Toggle = fn(&mut Style) -> &mut bool;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    /// For a `[text](target)` link: the target.
    pub link: Option<String>,
}

/// Split one line or paragraph into styled spans.
pub fn inline(src: &str, links: bool) -> Vec<Span> {
    // A marker left open at the end was not formatting: read again with
    // that kind of marker taken as text. Five kinds, so at most six reads.
    let mut disabled = 0u8;
    loop {
        match inline_with(src, links, disabled) {
            Ok(spans) => return spans,
            Err(kind) => disabled |= 1 << kind,
        }
    }
}

fn inline_with(src: &str, links: bool, disabled: u8) -> Result<Vec<Span>, usize> {
    let mut open: Vec<usize> = Vec::new();
    let mut out: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut buf = String::new();
    let b = src.as_bytes();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<Span>, style: Style| {
        if !buf.is_empty() {
            out.push(Span { text: std::mem::take(buf), style, link: None });
        }
    };
    while i < b.len() {
        let rest = &src[i..];
        // Inside code nothing else is a marker.
        if style.code {
            if rest.starts_with('`') {
                flush(&mut buf, &mut out, style);
                style.code = false;
                i += 1;
            } else {
                let ch = rest.chars().next().unwrap_or(' ');
                buf.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        if rest.starts_with('\\') && rest.len() > 1 {
            let ch = rest[1..].chars().next().unwrap_or('\\');
            if "\\*_~`|[]()".contains(ch) {
                buf.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
        }
        if disabled & (1 << 5) == 0 && rest.starts_with('`') && rest[1..].contains('`') {
            flush(&mut buf, &mut out, style);
            style.code = true;
            i += 1;
            continue;
        }
        let toggles: [(&str, Toggle); 5] = [
            ("**", |s| &mut s.bold),
            ("~~", |s| &mut s.strike),
            ("||", |s| &mut s.spoiler),
            ("*", |s| &mut s.italic),
            ("_", |s| &mut s.italic),
        ];
        let mut toggled = false;
        for (kind, (mark, field)) in toggles.into_iter().enumerate() {
            if disabled & (1 << kind) != 0 || !rest.starts_with(mark) {
                continue;
            }
            let on = *field(&mut style);
            // An opening marker counts only when its partner follows and it
            // hugs a word: "2 * 3 * 4" and snake_case stay as typed.
            let after = &rest[mark.len()..];
            let opens = !on
                && after.contains(mark)
                && !after.starts_with(char::is_whitespace)
                && (mark != "_" || i == 0 || !src[..i].ends_with(|c: char| c.is_alphanumeric()));
            // A close needs text since the open, and the open of this kind.
            let closes = on && !buf.is_empty() && !buf.ends_with(char::is_whitespace) && open.contains(&kind);
            if opens || closes {
                if opens {
                    open.push(kind);
                } else {
                    open.retain(|k| *k != kind);
                }
                flush(&mut buf, &mut out, style);
                *field(&mut style) = !on;
                i += mark.len();
                toggled = true;
                break;
            }
        }
        if toggled {
            continue;
        }
        if links && rest.starts_with('[') {
            if let Some((text, target, used)) = parse_link(rest) {
                flush(&mut buf, &mut out, style);
                out.push(Span { text: text.to_owned(), style, link: Some(target.to_owned()) });
                i += used;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        buf.push(ch);
        i += ch.len_utf8();
    }
    if let Some(kind) = open.first() {
        return Err(*kind);
    }
    flush(&mut buf, &mut out, style);
    Ok(out)
}

fn parse_link(s: &str) -> Option<(&str, &str, usize)> {
    let close = s.find("](")?;
    let text = &s[1..close];
    if text.is_empty() || text.contains('[') || text.contains('\n') {
        return None;
    }
    let rest = &s[close + 2..];
    let end = rest.find(')')?;
    let target = &rest[..end];
    if target.is_empty() || target.contains(char::is_whitespace) {
        return None;
    }
    Some((text, target, close + 2 + end + 1))
}

/// True when `src` has any formatting at all, so plain messages keep the
/// fast plain-label path.
pub fn has_markup(src: &str) -> bool {
    src.contains(['*', '_', '~', '`', '|'])
}

/// The spans with spoilers removed from view, for previews and notifications.
pub fn plain(src: &str) -> String {
    inline(src, false)
        .into_iter()
        .map(|s| if s.style.spoiler { "▒▒▒".to_owned() } else { s.text })
        .collect()
}



/// A block of the guide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(u8, String),
    Para(String),
    Bullet(String),
    Numbered(u32, String),
    Code(String),
    Note(String),
}

/// Split a guide page into blocks.
pub fn blocks(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para = String::new();
    let mut code: Option<String> = None;
    let mut note = String::new();
    let end_para = |para: &mut String, out: &mut Vec<Block>| {
        if !para.trim().is_empty() {
            out.push(Block::Para(para.trim().to_owned()));
        }
        para.clear();
    };
    let end_note = |note: &mut String, out: &mut Vec<Block>| {
        if !note.trim().is_empty() {
            out.push(Block::Note(note.trim().to_owned()));
        }
        note.clear();
    };
    for raw in src.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(c) = &mut code {
            if line.trim_start().starts_with("```") {
                out.push(Block::Code(std::mem::take(c)));
                code = None;
            } else {
                if !c.is_empty() {
                    c.push('\n');
                }
                c.push_str(line);
            }
            continue;
        }
        let t = line.trim();
        if t.starts_with("```") {
            end_para(&mut para, &mut out);
            end_note(&mut note, &mut out);
            code = Some(String::new());
            continue;
        }
        if let Some(n) = t.strip_prefix('>') {
            end_para(&mut para, &mut out);
            if !note.is_empty() {
                note.push(' ');
            }
            note.push_str(n.trim());
            continue;
        }
        end_note(&mut note, &mut out);
        if t.is_empty() {
            end_para(&mut para, &mut out);
            continue;
        }
        let hashes = t.bytes().take_while(|b| *b == b'#').count();
        if (1..=3).contains(&hashes) && t[hashes..].starts_with(' ') {
            end_para(&mut para, &mut out);
            out.push(Block::Heading(hashes as u8, t[hashes..].trim().to_owned()));
            continue;
        }
        if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            end_para(&mut para, &mut out);
            out.push(Block::Bullet(item.trim().to_owned()));
            continue;
        }
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && digits < 4 && t[digits..].starts_with(". ") {
            end_para(&mut para, &mut out);
            let n = t[..digits].parse().unwrap_or(1);
            out.push(Block::Numbered(n, t[digits + 2..].trim().to_owned()));
            continue;
        }
        // A line that continues a list item joins it.
        if para.is_empty() && raw.starts_with("  ") {
            if let Some(Block::Bullet(s) | Block::Numbered(_, s)) = out.last_mut() {
                s.push(' ');
                s.push_str(t);
                continue;
            }
        }
        if !para.is_empty() {
            para.push(' ');
        }
        para.push_str(t);
    }
    if let Some(c) = code {
        out.push(Block::Code(c));
    }
    end_note(&mut note, &mut out);
    end_para(&mut para, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(src: &str) -> Vec<(String, Style)> {
        inline(src, false).into_iter().map(|s| (s.text, s.style)).collect()
    }

    #[test]
    fn plain_text_is_one_span() {
        assert_eq!(styles("hello there"), vec![("hello there".into(), Style::default())]);
    }

    #[test]
    fn bold_italic_code_spoiler() {
        let s = styles("a **b** *c* `d*e` ||f|| ~~g~~");
        let bold = s.iter().find(|(t, _)| t == "b").unwrap().1;
        assert!(bold.bold);
        assert!(s.iter().find(|(t, _)| t == "c").unwrap().1.italic);
        let code = s.iter().find(|(t, _)| t == "d*e").unwrap().1;
        assert!(code.code && !code.italic);
        assert!(s.iter().find(|(t, _)| t == "f").unwrap().1.spoiler);
        assert!(s.iter().find(|(t, _)| t == "g").unwrap().1.strike);
    }

    #[test]
    fn lone_markers_stay_as_typed() {
        for src in ["2 * 3 = 6", "snake_case_name", "a ** b", "price: 5*", "||", "`", "**", "a_b_c"] {
            let text: String = inline(src, false).into_iter().map(|s| s.text).collect();
            assert_eq!(text, src, "{src}");
            assert!(inline(src, false).iter().all(|s| s.style == Style::default()), "{src}");
        }
    }

    #[test]
    fn escapes_and_unicode_do_not_panic() {
        let text: String = inline(r"\*not\* é**ü**ñ `ß", false).into_iter().map(|s| s.text).collect();
        assert_eq!(text, "*not* éüñ `ß");
        for src in ["*", "**a", "||é", "~~", "_", "[a](", "[](x)", "\\", "é\\"] {
            let _ = inline(src, true);
        }
    }

    #[test]
    fn links_only_when_asked() {
        let with = inline("see [Voice](voice) now", true);
        assert_eq!(with[1].link.as_deref(), Some("voice"));
        assert!(inline("see [Voice](voice) now", false).iter().all(|s| s.link.is_none()));
    }

    #[test]
    fn plain_hides_spoilers() {
        assert_eq!(plain("the end: ||he lives||"), "the end: ▒▒▒");
    }

    #[test]
    fn blocks_of_a_page() {
        let b = blocks("# Title\n\nSome text\nmore.\n\n- one\n- two\n\n1. first\n\n> A tip\n> continues\n\n```\ncode\n```\n");
        assert_eq!(b[0], Block::Heading(1, "Title".into()));
        assert_eq!(b[1], Block::Para("Some text more.".into()));
        assert_eq!(b[2], Block::Bullet("one".into()));
        assert_eq!(b[4], Block::Numbered(1, "first".into()));
        assert_eq!(b[5], Block::Note("A tip continues".into()));
        assert_eq!(b[6], Block::Code("code".into()));
    }
}
