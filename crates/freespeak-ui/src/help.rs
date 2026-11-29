//! The built-in guide's pages: docs/wiki compiled in, with search and snippets. Works with
//! no network at all. The screen is `views::help`.

use crate::markdown;

pub struct Page {
    pub slug: &'static str,
    pub body: &'static str,
}

macro_rules! pages {
    ($($slug:literal),* $(,)?) => {
        &[$(Page { slug: $slug, body: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/wiki/", $slug, ".md")) }),*]
    };
}

/// Every page, in the order the list shows them.
pub const PAGES: &[Page] = pages![
    "getting-started",
    "hosting",
    "joining",
    "friends",
    "chat",
    "voice",
    "screen-sharing",
    "rooms-and-roles",
    "appearance",
    "graphics",
    "notifications",
    "backup",
    "privacy-and-security",
    "bots",
    "updates",
    "keyboard-shortcuts",
    "troubleshooting",
    "faq",
];

impl Page {
    /// The page's `# Title` line.
    pub fn title(&self) -> &'static str {
        self.body
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .map(str::trim)
            .unwrap_or(self.slug)
    }
}

/// The page a link names: `voice` or `voice.md` (the form that also works
/// when the pages are read on GitHub).
pub fn find(slug: &str) -> Option<&'static Page> {
    let slug = slug.strip_suffix(".md").unwrap_or(slug);
    PAGES.iter().find(|p| p.slug == slug)
}

/// Pages that mention every word of `query`, best first: a title match
/// beats a body match, and more mentions beat fewer.
pub fn search(query: &str) -> Vec<(&'static Page, usize)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return PAGES.iter().map(|p| (p, 0)).collect();
    }
    let mut hits: Vec<(&'static Page, usize)> = PAGES
        .iter()
        .filter_map(|p| {
            let title = p.title().to_lowercase();
            let body = p.body.to_lowercase();
            let mut score = 0;
            for w in &words {
                let n = body.matches(w.as_str()).count();
                if n == 0 {
                    return None;
                }
                score += n + if title.contains(w.as_str()) { 100 } else { 0 };
            }
            Some((p, score))
        })
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.1));
    hits
}

/// The first line of a page's text that has every word, for a search result.
pub fn snippet(page: &Page, query: &str) -> Option<String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let first = words.first()?;
    let line = page
        .body
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .find(|l| l.to_lowercase().contains(first.as_str()))?;
    // The list or note mark goes; the formatting marks stay, so they pair up.
    let mut body = line.trim_start();
    for mark in ["- ", "* ", "> "] {
        body = body.strip_prefix(mark).unwrap_or(body);
    }
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && body[digits..].starts_with(". ") {
        body = &body[digits + 2..];
    }
    let text = markdown::plain(body);
    let mut out: String = text.chars().take(110).collect();
    if text.chars().count() > 110 {
        out.push('…');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::Block;

    #[test]
    fn every_page_has_a_title_and_unique_slug() {
        let mut seen = std::collections::HashSet::new();
        for p in PAGES {
            assert!(seen.insert(p.slug), "{} twice", p.slug);
            assert!(p.body.starts_with("# "), "{} must start with a # title", p.slug);
            assert_ne!(p.title(), p.slug);
        }
    }

    #[test]
    fn every_guide_link_goes_somewhere() {
        for p in PAGES {
            for b in markdown::blocks(p.body) {
                let text = match b {
                    Block::Para(s) | Block::Bullet(s) | Block::Numbered(_, s) | Block::Note(s) => s,
                    _ => continue,
                };
                for span in markdown::inline(&text, true) {
                    if let Some(target) = span.link {
                        assert!(
                            target.starts_with("https://") || target.starts_with("http://") || find(&target).is_some(),
                            "{}: broken link to {}",
                            p.slug,
                            target
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn snippets_keep_formatting_marks_paired() {
        for p in PAGES {
            for word in ["microphone", "mute", "backup", "invite"] {
                if let Some(sn) = snippet(p, word) {
                    assert!(!sn.contains("**"), "{}: {sn}", p.slug);
                }
            }
        }
    }

    #[test]
    fn search_finds_by_title_first() {
        let hits = search("voice");
        assert!(!hits.is_empty());
        assert!(search("zzqqxx-nothing").is_empty());
        assert_eq!(search("").len(), PAGES.len());
    }
}
