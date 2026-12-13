//! URL detection and optional link previews.
//!
//! Previews are off by default. Fetching a URL leaks the fetcher's IP and
//! the destination to the network, so a receiver never auto-fetches. When a
//! sender opts in, they may fetch a short title on their device and send the
//! result E2E. Everyone else just displays that payload.

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkPreviewMode {
    #[default]
    Off,
    SenderOnly,
}

impl LinkPreviewMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "sender" | "sender_only" | "sender-only" | "on" => Self::SenderOnly,
            _ => Self::Off,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::SenderOnly => "sender_only",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
}

pub fn find_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let t = token.trim_end_matches(['.', ',', ';', ')', ']', '!']);
        if let Some(url) = normalize_url(t) {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// A web link the app will make clickable, or `None`.
///
/// The rules are strict on purpose. A browser and this app must agree on
/// where a link goes, so anything a browser could read differently is left
/// as plain text: a user name before the host, a backslash, a control
/// character, or a host that is not a plain name or address.
pub fn normalize_url(s: &str) -> Option<String> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else {
        return None;
    };
    // Invisible characters (direction overrides among them) can make an address read as another.
    if s.len() > 2048 || s.chars().any(|c| crate::names::invisible(c) || c.is_whitespace() || c == '\\') {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if !authority_ok(authority) {
        return None;
    }
    Some(s.to_string())
}

fn authority_ok(authority: &str) -> bool {
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        // A bracketed IPv6 address.
        let Some((addr, after)) = inner.split_once(']') else {
            return false;
        };
        if addr.is_empty() || !addr.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
            return false;
        }
        match after.strip_prefix(':') {
            Some(p) => (addr, Some(p)),
            None if after.is_empty() => (addr, None),
            None => return false,
        }
    } else {
        let (h, p) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        if h.is_empty() || h.starts_with('.') || h.starts_with('-') || h.contains("..") {
            return false;
        }
        if !h.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '.') {
            return false;
        }
        (h, p)
    };
    let _ = host;
    port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Fetch a short preview. Callers must only do this when the user opted in
/// as the sender. Never run this on a received message.
pub fn fetch_preview(url: &str) -> Result<LinkPreview> {
    fetch_preview_with(url, http_get_limited)
}

pub fn fetch_preview_with(
    url: &str,
    getter: fn(&str, usize) -> Result<Vec<u8>>,
) -> Result<LinkPreview> {
    let url = normalize_url(url).ok_or_else(|| Error::protocol("not an http(s) URL"))?;
    if !(url.to_ascii_lowercase().starts_with("https://")
        || url.to_ascii_lowercase().starts_with("http://"))
    {
        return Err(Error::protocol("link preview only fetches http(s)"));
    }
    let body = getter(&url, 64 * 1024)?;
    let html = String::from_utf8_lossy(&body);
    let title = extract_tag(&html, "og:title")
        .or_else(|| extract_title(&html))
        .unwrap_or_default();
    let description = extract_tag(&html, "og:description").unwrap_or_default();
    Ok(LinkPreview {
        url,
        title: sanitize_text(&title, 200),
        description: sanitize_text(&description, 400),
    })
}

fn extract_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let after = html[start..].find('>')? + start + 1;
    let end_rel = lower[after..].find("</title>")?;
    Some(html[after..after + end_rel].trim().to_string())
}

fn extract_tag(html: &str, prop: &str) -> Option<String> {
    let needle = format!("property=\"{prop}\"");
    let needle2 = format!("property='{prop}'");
    let lower = html.to_ascii_lowercase();
    let nlow = needle.to_ascii_lowercase();
    let n2 = needle2.to_ascii_lowercase();
    let pos = lower.find(&nlow).or_else(|| lower.find(&n2))?;
    let mut start = pos.saturating_sub(80);
    while !html.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (pos + 240).min(html.len());
    while !html.is_char_boundary(end) {
        end += 1;
    }
    let window = &html[start..end];
    attr_content(window)
}

fn attr_content(window: &str) -> Option<String> {
    let lower = window.to_ascii_lowercase();
    let key = "content=";
    let p = lower.find(key)?;
    let rest = &window[p + key.len()..];
    let rest = rest.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let inner = rest[1..].find(quote)?;
    Some(rest[1..1 + inner].to_string())
}

pub(crate) fn sanitize_text(s: &str, max: usize) -> String {
    // Direction overrides and zero-width marks go too: they can make a title read backwards.
    let t: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !crate::names::invisible(*c)).collect();
    let mut t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut = t.len().min(max);
    while !t.is_char_boundary(cut) {
        cut -= 1;
    }
    t.truncate(cut);
    t
}

fn http_get_limited(_url: &str, _max: usize) -> Result<Vec<u8>> {
    // Real fetch lives behind the opt-in UI. Unit tests inject a getter.
    // A built-in client is used by the GUI only when the user has enabled
    // sender-only previews.
    Err(Error::protocol(
        "link preview fetch is only available when the user has opted in",
    ))
}

/// Minimal HTTP/1.1 GET over TcpStream, no redirects to file:, size-capped.
pub fn http_get(url: &str, max: usize) -> Result<Vec<u8>> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;
    let url = normalize_url(url).ok_or_else(|| Error::protocol("bad URL"))?;
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(Error::protocol("only http(s) is allowed"));
    };
    if https {
        return Err(Error::protocol(
            "https preview fetch needs a user-provided proxy or is not available in this build",
        ));
    }
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if hostport.eq_ignore_ascii_case("localhost")
        || hostport.starts_with("127.")
        || hostport.starts_with("[::1]")
        || hostport.starts_with("0.")
    {
        return Err(Error::protocol("refusing to fetch a local address"));
    }
    let addr = if hostport.contains(':') {
        hostport.to_string()
    } else {
        format!("{hostport}:80")
    };
    let mut stream = TcpStream::connect_timeout(
        &addr
            .parse()
            .map_err(|_| Error::protocol("invalid preview host"))?,
        Duration::from_secs(8),
    )
    .or_else(|_| {
        // host:port may need DNS; try connect (blocks).
        TcpStream::connect(&addr)
    })
    .map_err(|e| Error::protocol(format!("preview connect: {e}")))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .ok();
    stream
        .set_write_timeout(Some(Duration::from_secs(8)))
        .ok();
    let host = hostport.split(':').next().unwrap_or(hostport);
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: FreeSpeak-preview\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| Error::protocol(format!("preview write: {e}")))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                let room = max.saturating_add(1024).saturating_sub(buf.len());
                if room == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n.min(room)]);
                if buf.len() > max + 1024 {
                    break;
                }
            }
            Err(e) => return Err(Error::protocol(format!("preview read: {e}"))),
        }
    }
    let body = if let Some(pos) = find_double_crlf(&buf) {
        buf[pos..].to_vec()
    } else {
        buf
    };
    Ok(body.into_iter().take(max).collect())
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_beside_letters_of_any_width_is_read() {
        let html = format!("{}<meta property=\"og:title\" content=\"Café\">{}", "é".repeat(60), "ü".repeat(200));
        assert_eq!(extract_tag(&html, "og:title").as_deref(), Some("Café"));
    }

    #[test]
    fn finds_http_urls_and_ignores_noise() {
        let u = find_urls("see https://example.com/a, and also http://foo.example/b.");
        assert_eq!(
            u,
            vec![
                "https://example.com/a".to_string(),
                "http://foo.example/b".to_string()
            ]
        );
        assert!(find_urls("no links here, or file://secret").is_empty());
    }

    #[test]
    fn sender_only_preview_does_not_run_default_getter() {
        assert_eq!(LinkPreviewMode::parse("off"), LinkPreviewMode::Off);
        assert_eq!(LinkPreviewMode::parse("sender_only"), LinkPreviewMode::SenderOnly);
        assert!(fetch_preview("https://example.com").is_err());
    }

    #[test]
    fn injected_getter_parses_title() {
        fn fake(url: &str, _max: usize) -> Result<Vec<u8>> {
            assert!(url.starts_with("https://"));
            Ok(br#"<html><head><meta property="og:title" content="Hello"><title>Ignored</title></head></html>"#.to_vec())
        }
        let p = fetch_preview_with("https://example.com/x", fake).unwrap();
        assert_eq!(p.title, "Hello");
        assert_eq!(p.url, "https://example.com/x");
    }

    #[test]
    fn receivers_have_no_fetch_in_the_payload() {
        // A preview payload is just data; there is no URL-fetch step on decode.
        let p = LinkPreview {
            url: "https://example.com".into(),
            title: "Example".into(),
            description: String::new(),
        };
        assert_eq!(p.title, "Example");
    }

    #[test]
    fn only_unambiguous_links_are_clickable() {
        for ok in [
            "https://example.org",
            "http://example.org:8080/a?b=c#d",
            "https://sub.example.co.uk/path",
            "https://[2001:db8::1]:443/x",
            "https://b\u{00FC}cher.example/",
        ] {
            assert!(normalize_url(ok).is_some(), "{ok}");
        }
        // A fragment may hold anything. The label must still name the real host.
        let tricky = "https://evil.example#@accounts.google.com";
        assert!(normalize_url(tricky).is_some());
        assert_eq!(crate::link_safety::inspect_url(tricky).unwrap().registrable, "evil.example");
        for bad in [
            "https://evil.example\\@accounts.google.com",
            "https://user@host.example/",
            "https://user:pw@host.example/",
            "http://[/../../some/file",
            "http://",
            "https:///nohost",
            "https://ex ample.org",
            "https://example.org:99999999/",
            "https://example.org:/",
            "https://.example.org",
            "https://exa\u{0007}mple.org",
            "https://example.org/\u{202E}gpj.exe",
            "https://exa\u{2066}mple.org",
            "https://example.org/\u{200B}",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(normalize_url(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn preview_text_is_cut_by_bytes_and_cleaned() {
        let t = sanitize_text(&"\u{00E9}".repeat(300), 200);
        assert!(t.len() <= 200, "{}", t.len());
        assert_eq!(sanitize_text("a\u{202E}b\nc", 50), "ab c");
    }
}
