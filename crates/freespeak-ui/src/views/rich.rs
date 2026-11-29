//! FreeSpeak's Markdown as RemedyUI rich text: one paragraph per message or guide line,
//! with bold, italic, strikethrough, code in the monospace family, spoilers hidden until
//! revealed, and links people can follow (Tab reaches them, screen readers read them).

use freespeak_core::art::{self, Seg};
use remedy_ui::core::Color;
use remedy_ui::view::{InlineObject, RichText, TextStylePatch};

use crate::markdown::{self, Span};

/// A link in a paragraph: where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A web address, opened in the browser after the person sees it.
    Web(String),
    /// A web address shown as other words (`[label](address)`): where it goes, and the words.
    Named(String, String),
    /// A page of the guide.
    Page(String),
    /// A hidden spoiler, by its place in the paragraph.
    Spoiler(usize),
}

/// How spans look: the code family, the colors of spoilers and links, and how large
/// FreeSpeak's own emoji are drawn in the text (0 leaves them as text).
#[derive(Clone, Debug)]
pub struct Look {
    pub mono: Vec<String>,
    pub spoiler: Color,
    pub link: Color,
    pub emoji: f32,
}

/// One of FreeSpeak's glyphs inside a paragraph: its inline object id, the glyph and tone,
/// and its `:name:` for screen readers and copying.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub id: u64,
    pub index: usize,
    pub tone: u8,
    pub name: String,
    /// Its side: a sticker in a line of text is drawn larger than an emoji.
    pub size: f32,
}

/// An emoji in a line of text, against the text's size.
pub const EMOJI_SCALE: f32 = 1.4;
/// A sticker in a line of text, against the text's size.
pub const STICKER_SCALE: f32 = 2.4;

impl Look {
    /// The look from a theme.
    pub fn of(theme: &remedy_ui::style::Theme) -> Self {
        Look { mono: theme.mono_families.clone(), spoiler: theme.colors.muted, link: theme.colors.accent, emoji: theme.type_scale.body * EMOJI_SCALE }
    }
}

/// The patch for one span's style.
fn patch(s: &Span, look: &Look, revealed: bool, link: Option<u64>) -> Option<TextStylePatch> {
    let st = s.style;
    if !(st.bold || st.italic || st.strike || st.code || st.spoiler || link.is_some()) {
        return None;
    }
    let mut p = TextStylePatch::default();
    if st.bold {
        p.weight = Some(700.0);
    }
    if st.italic {
        p.italic = Some(true);
    }
    if st.strike {
        p.strikethrough = Some(true);
    }
    if st.code {
        p.families = Some(look.mono.clone());
    }
    if st.spoiler && !revealed {
        p.color = Some(look.spoiler.with_alpha(0.0));
    }
    if let Some(id) = link {
        p.link = Some(id);
        p.underline = Some(!st.spoiler);
        if !st.spoiler {
            p.color = Some(look.link);
        }
    }
    Some(p)
}

/// `src` as one paragraph. `links` reads `[text](target)` (the guide); chat leaves it off
/// and finds bare web addresses itself. `revealed` lists the spoilers shown. The targets
/// are returned by link id (the index in the list).
pub fn paragraph(src: &str, links: bool, look: &Look, revealed: &[usize]) -> (RichText, Vec<Target>) {
    let (out, targets, _) = paragraph_with_glyphs(src, links, look, revealed);
    (out, targets)
}

/// [`paragraph`], with FreeSpeak's emoji and `:name:` glyphs as inline objects the size of
/// `look.emoji` (outside code), returned so their pictures can be drawn in their boxes.
pub fn paragraph_with_glyphs(src: &str, links: bool, look: &Look, revealed: &[usize]) -> (RichText, Vec<Target>, Vec<Glyph>) {
    let src = visible_bidi(src);
    let spans = markdown::inline(&src, links);
    let mut out = RichText::new();
    let mut targets = Vec::new();
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut spoiler_no = 0usize;
    for s in &spans {
        let mut link = None;
        if let Some(t) = &s.link {
            let target = if !(t.starts_with("https://") || t.starts_with("http://")) {
                Target::Page(t.clone())
            } else if s.text.trim() == t.trim() {
                Target::Web(t.clone())
            } else {
                Target::Named(t.clone(), s.text.clone())
            };
            targets.push(target);
            link = Some(targets.len() as u64 - 1);
        }
        let mut revealed_now = true;
        if s.style.spoiler {
            revealed_now = revealed.contains(&spoiler_no);
            if !revealed_now && link.is_none() {
                targets.push(Target::Spoiler(spoiler_no));
                link = Some(targets.len() as u64 - 1);
            }
            spoiler_no += 1;
        }
        if s.link.is_none() && !s.style.code && !links {
            // Bare web addresses in chat become links; glyphs outside them become pictures.
            let p = patch(s, look, revealed_now, link);
            if look.emoji > 0.0 && revealed_now && (s.text.contains(':') || !s.text.is_ascii()) {
                let lib = art::builtin();
                for seg in lib.segments(&s.text) {
                    match seg {
                        Seg::Text(t) => push_with_urls(&mut out, &mut targets, t, p.clone(), look, link.is_some()),
                        Seg::Glyph { index, tone, src } => {
                            let id = glyphs.len() as u64 + 1;
                            let name = lib.get(index).map(art::Glyph::shortcode).unwrap_or_else(|| src.to_owned());
                            let sticker = lib.get(index).is_some_and(|g| g.kind == art::Kind::Sticker);
                            let size = if sticker { look.emoji / EMOJI_SCALE * STICKER_SCALE } else { look.emoji };
                            out.push_object(InlineObject { id, width: size, height: size, baseline: Some(size * 0.8) });
                            glyphs.push(Glyph { id, index, tone, name, size });
                        }
                    }
                }
            } else {
                push_with_urls(&mut out, &mut targets, &s.text, p, look, link.is_some());
            }
            continue;
        }
        match patch(s, look, revealed_now, link) {
            Some(p) => out.push_styled(&s.text, p),
            None => out.push_text(&s.text),
        }
    }
    (out, targets, glyphs)
}

/// Text with any `http(s)://` addresses in it made into links.
fn push_with_urls(out: &mut RichText, targets: &mut Vec<Target>, text: &str, base: Option<TextStylePatch>, look: &Look, already_link: bool) {
    let mut rest = text;
    loop {
        if already_link {
            break;
        }
        let at = match (rest.find("https://"), rest.find("http://")) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => break,
        };
        let (before, from) = rest.split_at(at);
        push(out, before, base.clone());
        let end = from.find(char::is_whitespace).unwrap_or(from.len());
        let (url, _after) = from.split_at(end);
        let url = url.trim_end_matches(['.', ',', ')', '!', '?', ';', ':', '\'', '"']);
        let after = &from[url.len()..];
        // Only what the app reads the same way a browser does becomes a link.
        if freespeak_core::links::normalize_url(url).is_none() {
            push(out, url, base.clone());
            rest = after;
            continue;
        }
        targets.push(Target::Web(url.to_owned()));
        let mut p = base.clone().unwrap_or_default();
        p.link = Some(targets.len() as u64 - 1);
        p.underline = Some(true);
        p.color = Some(look.link);
        out.push_styled(url, p);
        rest = after;
        let _ = end;
    }
    push(out, rest, base);
}

/// Text with its direction overrides and isolates shown as a mark: hidden, they can make
/// "invoice_<RLO>fdp.exe" read as "invoice_exe.pdf".
fn visible_bidi(s: &str) -> std::borrow::Cow<'_, str> {
    let bidi = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    if s.chars().any(bidi) {
        s.chars().map(|c| if bidi(c) { '\u{FFFD}' } else { c }).collect::<String>().into()
    } else {
        s.into()
    }
}

fn push(out: &mut RichText, s: &str, p: Option<TextStylePatch>) {
    if s.is_empty() {
        return;
    }
    match p {
        Some(p) => out.push_styled(s, p),
        None => out.push_text(s),
    }
}

/// The paragraph's words without formatting, for screen readers and copying.
pub fn plain(src: &str) -> String {
    markdown::plain(src)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look { mono: vec!["JetBrains Mono".into()], spoiler: Color::BLACK, link: Color::WHITE, emoji: 0.0 }
    }

    #[test]
    fn formatting_becomes_spans_and_links_become_targets() {
        let (rt, targets) = paragraph("**hi** see https://example.org/a. ok", false, &look(), &[]);
        assert_eq!(rt.as_str(), "hi see https://example.org/a. ok");
        assert_eq!(targets, vec![Target::Web("https://example.org/a".into())]);
        let (rt, targets) = paragraph("a ||secret|| b", false, &look(), &[]);
        assert_eq!(rt.as_str(), "a secret b");
        assert_eq!(targets, vec![Target::Spoiler(0)]);
        let (_, targets) = paragraph("a ||secret|| b", false, &look(), &[0]);
        assert!(targets.is_empty(), "a revealed spoiler is plain text");
        let (rt, targets) = paragraph("[Hosting](hosting) and [site](https://x.org)", true, &look(), &[]);
        assert_eq!(rt.as_str(), "Hosting and site");
        assert_eq!(targets, vec![Target::Page("hosting".into()), Target::Named("https://x.org".into(), "site".into())]);
    }

    #[test]
    fn only_clear_addresses_become_links_and_labels_are_kept() {
        let (rt, targets) = paragraph("go https://accounts.google.com@evil.example/ now", false, &look(), &[]);
        assert!(targets.is_empty(), "an address with a user name became a link");
        assert_eq!(rt.as_str(), "go https://accounts.google.com@evil.example/ now");
        let (_, targets) = paragraph("[https://paypal.com](https://evil.example)", true, &look(), &[]);
        assert_eq!(targets, vec![Target::Named("https://evil.example".into(), "https://paypal.com".into())]);
        let (_, targets) = paragraph("[https://x.org](https://x.org)", true, &look(), &[]);
        assert_eq!(targets, vec![Target::Web("https://x.org".into())]);
        let (rt, _) = paragraph("invoice_\u{202E}fdp.exe", false, &look(), &[]);
        assert_eq!(rt.as_str(), "invoice_\u{FFFD}fdp.exe", "a direction override is shown");
    }

    #[test]
    fn glyphs_become_inline_objects_named_by_their_shortcode() {
        let mut l = look();
        l.emoji = 20.0;
        let (rt, _, glyphs) = paragraph_with_glyphs("gg :fire: ok", false, &l, &[]);
        assert_eq!(glyphs.len(), 1);
        assert_eq!(glyphs[0].name, ":fire:");
        assert_eq!(rt.objects().len(), 1);
        let object = char::from_u32(0xFFFC).map(String::from).unwrap_or_default();
        assert_eq!(rt.as_str(), format!("gg {object} ok"));
        let (_, _, none) = paragraph_with_glyphs("`:fire:` and 12:30", false, &l, &[]);
        assert!(none.is_empty(), "code and times stay text");
    }
}
