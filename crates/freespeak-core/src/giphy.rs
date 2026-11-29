//! Opt-in GIF search through GIPHY, with the user's own API key.
//!
//! FreeSpeak runs no service and ships no secret, so there is no built-in
//! key: a user who wants online search creates a free key at
//! developers.giphy.com and pastes it in Settings. The key is sealed on this
//! device with the local identity, like the update token
//! ([`save_key`], [`load_key`]).
//!
//! Nothing here runs unless the user turned search on, chose a route, and
//! the space's host allows it ([`route`]). The search request is the only
//! thing sent to GIPHY's API: no analytics pings, no random id, no session.
//! Media URLs are fetched with GIPHY's tracking query string removed.
//!
//! Sending: the sender's device downloads the chosen GIF (at most
//! [`crate::gifs::MAX_IMPORT_BYTES`]), checks it is a real GIF the same way a
//! library import is checked, and sends the bytes end-to-end encrypted like
//! any other GIF. Receivers never contact GIPHY, and no GIPHY link is sent.

use std::fs;
use std::path::Path;

use crate::error::{Error, Result};
use crate::gifs::{GifSearchConfig, GifSearchVia, MAX_IMPORT_BYTES};
use crate::identity::DeviceIdentity;
use crate::paths::DataDir;
use crate::update::{https_get_private, PrivateGetError};
use crate::vault;

pub const API_BASE: &str = "https://api.giphy.com/v1/gifs";
/// Where a user creates their own free API key.
pub const DEVELOPERS_URL: &str = "https://developers.giphy.com/dashboard/";
/// GIPHY's content ratings, mildest first.
pub const RATINGS: [&str; 4] = ["g", "pg", "pg-13", "r"];
pub const DEFAULT_RATING: &str = "pg-13";
/// Results per page.
pub const PAGE_SIZE: u32 = 24;
/// GIPHY refuses offsets past this.
pub const MAX_OFFSET: u32 = 4999;
/// GIPHY's longest search phrase, in characters.
pub const MAX_QUERY_CHARS: usize = 50;
/// A page of results is JSON; a full page is well under this.
pub const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
/// One grid thumbnail (a small still GIF).
pub const MAX_THUMB_BYTES: u64 = 1024 * 1024;
pub const API_TIMEOUT_SECS: u32 = 15;
pub const THUMB_TIMEOUT_SECS: u32 = 15;
pub const GIF_TIMEOUT_SECS: u32 = 60;

/// The rating as GIPHY spells it; anything unknown is the default.
pub fn normalize_rating(r: &str) -> &'static str {
    let r = r.trim().to_ascii_lowercase();
    RATINGS
        .iter()
        .find(|x| **x == r)
        .copied()
        .unwrap_or(DEFAULT_RATING)
}

/// Why search cannot run right now. The GUI says each one in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The user has not turned online search on (the default).
    Off,
    /// The host of this space does not allow members to search online.
    HostForbids,
    /// Search is on but no route (direct or proxy) is chosen.
    NoRoute,
    /// Searching through the host is not built yet.
    HostRoute,
    /// A custom search URL is configured; only GIPHY is built in.
    CustomProvider,
    /// The proxy route is chosen but no proxy is set.
    NoProxy,
    /// No GIPHY API key is saved on this device.
    NoKey,
}

/// How a request leaves this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub proxy: Option<String>,
}

/// True when the provider setting is a custom URL rather than a name.
fn is_custom_provider(provider: &str) -> bool {
    provider.contains("://") || provider.contains('{')
}

/// Decide whether a search may run, and how. `host_allows` is the space's
/// policy (`gif_search_allowed`); in a direct message, or in a space this
/// device hosts, the caller passes true. `http_proxy` is the general proxy
/// for opt-in features, used by the proxy route when no GIF proxy is set.
pub fn route(
    cfg: &GifSearchConfig,
    http_proxy: Option<&str>,
    host_allows: bool,
    has_key: bool,
) -> std::result::Result<Route, Unavailable> {
    if !cfg.enabled {
        return Err(Unavailable::Off);
    }
    if !host_allows {
        return Err(Unavailable::HostForbids);
    }
    if is_custom_provider(&cfg.provider) {
        return Err(Unavailable::CustomProvider);
    }
    let proxy = match cfg.via {
        GifSearchVia::Off => return Err(Unavailable::NoRoute),
        GifSearchVia::Host => return Err(Unavailable::HostRoute),
        GifSearchVia::Direct => None,
        GifSearchVia::Proxy => {
            let p = cfg
                .proxy
                .as_deref()
                .or(http_proxy)
                .map(str::trim)
                .filter(|p| !p.is_empty());
            match p {
                Some(p) => Some(p.to_string()),
                None => return Err(Unavailable::NoProxy),
            }
        }
    };
    if !has_key {
        return Err(Unavailable::NoKey);
    }
    Ok(Route { proxy })
}

/// What to ask GIPHY for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Trending,
    Search(String),
}

/// A plausible GIPHY key: letters and digits only, so it can never break
/// out of the query string.
pub fn valid_key(key: &str) -> bool {
    (8..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The API URL for one page. The key is in it, so the URL is only ever
/// handed to [`https_get_private`], never logged or shown.
pub fn page_url(key: &str, query: &Query, rating: &str, offset: u32) -> Result<String> {
    if !valid_key(key) {
        return Err(Error::protocol("the GIPHY API key is not valid"));
    }
    if offset > MAX_OFFSET {
        return Err(Error::protocol("no more GIPHY results"));
    }
    let rating = normalize_rating(rating);
    match query {
        Query::Trending => Ok(format!(
            "{API_BASE}/trending?api_key={key}&limit={PAGE_SIZE}&offset={offset}&rating={rating}"
        )),
        Query::Search(q) => {
            let q = q.trim();
            if q.is_empty() {
                return Err(Error::protocol("type something to search for"));
            }
            if q.chars().count() > MAX_QUERY_CHARS || q.chars().any(char::is_control) {
                return Err(Error::protocol("GIF search query is empty or too long"));
            }
            Ok(format!(
                "{API_BASE}/search?api_key={key}&q={}&limit={PAGE_SIZE}&offset={offset}&rating={rating}",
                url_encode(q)
            ))
        }
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// One result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GiphyGif {
    /// GIPHY's id: letters and digits only.
    pub id: String,
    pub title: String,
    /// A small still GIF for the grid.
    pub thumb_url: String,
    /// Animated renditions to send, best first, each with the size GIPHY
    /// states when it states one.
    pub renditions: Vec<(String, Option<u64>)>,
}

impl GiphyGif {
    /// The name the GIF is sent under.
    pub fn file_name(&self) -> String {
        format!("giphy-{}.gif", self.id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub gifs: Vec<GiphyGif>,
    /// Offset of the next page, when there is one.
    pub next_offset: Option<u32>,
}

/// True for an https URL on GIPHY's media hosts. Anything else in a
/// response is ignored, so a result can never point the client elsewhere.
pub fn is_giphy_media_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains(['@', ':']) {
        return false;
    }
    let Some(sub) = host.strip_suffix(".giphy.com") else {
        return false;
    };
    sub == "i"
        || sub == "media"
        || sub
            .strip_prefix("media")
            .is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The media URL without its query string (GIPHY puts analytics ids
/// there) or fragment. The file is the same without them.
pub fn clean_media_url(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or("").to_string()
}

/// Read a page of GIPHY results. Results without a usable id, thumbnail or
/// GIPHY-hosted GIF are skipped.
pub fn parse_response(body: &str) -> Result<Page> {
    let root = json::parse(body).ok_or_else(|| Error::protocol("GIPHY sent a response FreeSpeak cannot read"))?;
    if let Some(status) = root.get("meta").and_then(|m| m.get("status")).and_then(json::Value::as_u64) {
        if status != 200 {
            return Err(Error::protocol("GIPHY refused the request"));
        }
    }
    let data = root
        .get("data")
        .and_then(json::Value::as_array)
        .ok_or_else(|| Error::protocol("GIPHY sent a response FreeSpeak cannot read"))?;
    let mut gifs = Vec::new();
    for item in data.iter().take(PAGE_SIZE as usize * 2) {
        if let Some(g) = parse_item(item) {
            gifs.push(g);
        }
    }
    let next_offset = root.get("pagination").and_then(|p| {
        let offset = p.get("offset").and_then(json::Value::as_u64)?;
        let count = p.get("count").and_then(json::Value::as_u64)?;
        let next = offset + count;
        let total = p.get("total_count").and_then(json::Value::as_u64);
        let more = count > 0 && total.is_none_or(|t| next < t) && next <= MAX_OFFSET as u64;
        more.then_some(next as u32)
    });
    Ok(Page { gifs, next_offset })
}

fn parse_item(item: &json::Value) -> Option<GiphyGif> {
    if item.get("type").and_then(json::Value::as_str).is_some_and(|t| t != "gif") {
        return None;
    }
    let id = item.get("id")?.as_str()?;
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let images = item.get("images")?;
    let media = |name: &str| -> Option<(String, Option<u64>)> {
        let r = images.get(name)?;
        let url = r.get("url")?.as_str()?;
        if !is_giphy_media_url(url) {
            return None;
        }
        let url = clean_media_url(url);
        if !url.to_ascii_lowercase().ends_with(".gif") {
            return None;
        }
        Some((url, r.get("size").and_then(json::Value::as_u64)))
    };
    let thumb_url = ["fixed_width_small_still", "fixed_width_still", "downsized_still", "original_still"]
        .iter()
        .find_map(|n| media(n))?
        .0;
    let mut renditions: Vec<(String, Option<u64>)> = Vec::new();
    for name in ["original", "downsized_large", "downsized_medium", "downsized"] {
        if let Some((url, size)) = media(name) {
            if size.is_some_and(|s| s > MAX_IMPORT_BYTES) || renditions.iter().any(|(u, _)| *u == url) {
                continue;
            }
            renditions.push((url, size));
        }
    }
    if renditions.is_empty() {
        return None;
    }
    let title: String = item
        .get("title")
        .and_then(json::Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    Some(GiphyGif {
        id: id.to_string(),
        title: title.trim().to_string(),
        thumb_url,
        renditions,
    })
}

fn net_error(e: PrivateGetError) -> Error {
    match e.http_status {
        Some(401) | Some(403) => Error::protocol("GIPHY refused the API key. Check the key in Settings."),
        Some(429) => Error::protocol("GIPHY's rate limit for this key was reached. Try again later."),
        _ if e.too_large => Error::protocol("the download from GIPHY was too large"),
        _ if e.timed_out => Error::Timeout,
        _ => Error::storage(format!("could not reach GIPHY: {e}")),
    }
}

/// Ask GIPHY for one page of trending or search results.
pub fn fetch_page(route: &Route, key: &str, query: &Query, rating: &str, offset: u32) -> Result<Page> {
    let url = page_url(key, query, rating, offset)?;
    let body = https_get_private(&url, route.proxy.as_deref(), MAX_RESPONSE_BYTES, API_TIMEOUT_SECS)
        .map_err(net_error)?;
    let text = String::from_utf8(body).map_err(|_| Error::protocol("GIPHY sent a response FreeSpeak cannot read"))?;
    parse_response(&text)
}

/// Download one grid thumbnail.
pub fn fetch_thumb(route: &Route, url: &str) -> Result<Vec<u8>> {
    if !is_giphy_media_url(url) {
        return Err(Error::protocol("not a GIPHY media address"));
    }
    https_get_private(&clean_media_url(url), route.proxy.as_deref(), MAX_THUMB_BYTES, THUMB_TIMEOUT_SECS)
        .map_err(net_error)
}

/// Download the GIF to send, trying smaller renditions when a larger one
/// is over the cap, and check it decodes exactly as a library import does.
pub fn fetch_for_send(route: &Route, gif: &GiphyGif) -> Result<Vec<u8>> {
    fetch_for_send_with(gif, |url| {
        https_get_private(url, route.proxy.as_deref(), MAX_IMPORT_BYTES, GIF_TIMEOUT_SECS)
    })
}

fn fetch_for_send_with(
    gif: &GiphyGif,
    mut get: impl FnMut(&str) -> std::result::Result<Vec<u8>, PrivateGetError>,
) -> Result<Vec<u8>> {
    let mut last = Error::protocol("that GIF is larger than 8 MiB");
    for (url, _) in &gif.renditions {
        if !is_giphy_media_url(url) {
            continue;
        }
        match get(&clean_media_url(url)) {
            Ok(bytes) => {
                crate::gifs::verify_gif_bytes(&bytes)?;
                return Ok(bytes);
            }
            // Too large: the next rendition is smaller.
            Err(e) if e.too_large => last = Error::protocol("that GIF is larger than 8 MiB"),
            Err(e) => return Err(net_error(e)),
        }
    }
    Err(last)
}

/// The user's GIPHY key, if one is saved on this device.
pub fn load_key(data_dir: &Path) -> Result<Option<String>> {
    let dir = DataDir::new(data_dir.to_path_buf());
    let path = dir.giphy_key();
    if !path.exists() || !dir.identity().exists() {
        return Ok(None);
    }
    let ident = fs::read(dir.identity())?;
    let key = vault::key_from_identity_file(&ident)?;
    let plain = vault::open(&key, vault::PURPOSE_GIPHY_KEY, &fs::read(&path)?)?;
    let text = String::from_utf8(plain).map_err(|_| Error::storage("the saved GIPHY key is damaged"))?;
    let text = text.trim();
    Ok(valid_key(text).then(|| text.to_string()))
}

/// Seal the key with the local identity and save it. Never in settings.txt.
pub fn save_key(data_dir: &Path, api_key: &str) -> Result<()> {
    let api_key = api_key.trim();
    if !valid_key(api_key) {
        return Err(Error::protocol("the GIPHY API key is not valid"));
    }
    let dir = DataDir::new(data_dir.to_path_buf());
    dir.ensure().map_err(|e| Error::storage(format!("data dir: {e}")))?;
    if !dir.identity().exists() {
        // The vault key comes from a local identity; mint one if the user
        // has not hosted or joined yet, as the update token does.
        DeviceIdentity::generate(false, "Local".to_string())?.save(&dir.identity())?;
    }
    let ident = fs::read(dir.identity())?;
    let key = vault::key_from_identity_file(&ident)?;
    let blob = vault::seal(&key, vault::PURPOSE_GIPHY_KEY, api_key.as_bytes())?;
    crate::storage::atomic_write(&dir.giphy_key(), &blob).map_err(|e| Error::storage(format!("GIPHY key: {e}")))
}

pub fn clear_key(data_dir: &Path) -> Result<()> {
    let path = DataDir::new(data_dir.to_path_buf()).giphy_key();
    if path.exists() {
        fs::remove_file(&path).map_err(|e| Error::storage(format!("GIPHY key: {e}")))?;
    }
    Ok(())
}

/// A small JSON reader: enough for GIPHY's responses, with a depth limit
/// and no recursion past it. Strings are UTF-8 with escapes and surrogate
/// pairs decoded; numbers keep their text.
pub(crate) mod json {
    use std::collections::BTreeMap;

    const MAX_DEPTH: usize = 32;

    #[derive(Clone, Debug, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<Value>),
        Obj(BTreeMap<String, Value>),
    }

    impl Value {
        pub fn get(&self, k: &str) -> Option<&Value> {
            match self {
                Value::Obj(o) => o.get(k),
                _ => None,
            }
        }
        pub fn as_str(&self) -> Option<&str> {
            match self {
                Value::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn as_array(&self) -> Option<&Vec<Value>> {
            match self {
                Value::Arr(a) => Some(a),
                _ => None,
            }
        }
        /// A whole number, written as a number or (as GIPHY writes sizes)
        /// as a string.
        pub fn as_u64(&self) -> Option<u64> {
            match self {
                Value::Num(n) | Value::Str(n) => n.trim().parse().ok(),
                _ => None,
            }
        }
    }

    pub fn parse(s: &str) -> Option<Value> {
        let mut p = Parser { b: s.as_bytes(), i: 0 };
        let v = p.value(0)?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }

    struct Parser<'a> {
        b: &'a [u8],
        i: usize,
    }

    impl Parser<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn eat(&mut self, lit: &[u8]) -> bool {
            if self.b[self.i..].starts_with(lit) {
                self.i += lit.len();
                true
            } else {
                false
            }
        }
        fn value(&mut self, depth: usize) -> Option<Value> {
            if depth > MAX_DEPTH {
                return None;
            }
            self.ws();
            match *self.b.get(self.i)? {
                b'n' => self.eat(b"null").then_some(Value::Null),
                b't' => self.eat(b"true").then_some(Value::Bool(true)),
                b'f' => self.eat(b"false").then_some(Value::Bool(false)),
                b'"' => self.string().map(Value::Str),
                b'[' => {
                    self.i += 1;
                    let mut out = Vec::new();
                    self.ws();
                    if self.eat(b"]") {
                        return Some(Value::Arr(out));
                    }
                    loop {
                        out.push(self.value(depth + 1)?);
                        self.ws();
                        if self.eat(b"]") {
                            return Some(Value::Arr(out));
                        }
                        if !self.eat(b",") {
                            return None;
                        }
                    }
                }
                b'{' => {
                    self.i += 1;
                    let mut out = BTreeMap::new();
                    self.ws();
                    if self.eat(b"}") {
                        return Some(Value::Obj(out));
                    }
                    loop {
                        self.ws();
                        let k = self.string()?;
                        self.ws();
                        if !self.eat(b":") {
                            return None;
                        }
                        let v = self.value(depth + 1)?;
                        out.insert(k, v);
                        self.ws();
                        if self.eat(b"}") {
                            return Some(Value::Obj(out));
                        }
                        if !self.eat(b",") {
                            return None;
                        }
                    }
                }
                b'-' | b'0'..=b'9' => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                    {
                        self.i += 1;
                    }
                    let text = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                    text.parse::<f64>().ok()?;
                    Some(Value::Num(text.to_string()))
                }
                _ => None,
            }
        }
        fn hex4(&mut self) -> Option<u32> {
            let h = self.b.get(self.i..self.i + 4)?;
            self.i += 4;
            u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
        }
        fn string(&mut self) -> Option<String> {
            if self.b.get(self.i) != Some(&b'"') {
                return None;
            }
            self.i += 1;
            let mut out: Vec<u8> = Vec::new();
            loop {
                let c = *self.b.get(self.i)?;
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).ok(),
                    b'\\' => {
                        let e = *self.b.get(self.i)?;
                        self.i += 1;
                        let ch = match e {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let hi = self.hex4()?;
                                let cp = if (0xD800..0xDC00).contains(&hi) {
                                    if !self.eat(b"\\u") {
                                        return None;
                                    }
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return None;
                                    }
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    hi
                                };
                                char::from_u32(cp)?
                            }
                            _ => return None,
                        };
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    c if c < 0x20 => return None,
                    c => out.push(c),
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_what_giphy_writes() {
            let v = parse(r#"{"a":[1,-2.5e3,"x\u00e9\ud83d\ude00\n"],"b":{"c":null,"d":true},"e":"12"}"#).unwrap();
            let a = v.get("a").unwrap().as_array().unwrap();
            assert_eq!(a[0].as_u64(), Some(1));
            assert_eq!(a[2].as_str(), Some("x\u{e9}\u{1F600}\n"));
            assert_eq!(v.get("e").unwrap().as_u64(), Some(12));
            assert_eq!(v.get("b").unwrap().get("d"), Some(&Value::Bool(true)));
            // Raw UTF-8 passes through whole.
            assert_eq!(parse("\"caf\u{e9} \u{1F431}\"").unwrap().as_str(), Some("caf\u{e9} \u{1F431}"));
        }

        #[test]
        fn refuses_broken_or_deep_input() {
            for bad in ["", "{", "[1,]", "{\"a\" 1}", "\"\\ud83d\"", "\"a\nb\"", "tru", "[1] x", "-"] {
                assert!(parse(bad).is_none(), "{bad:?}");
            }
            let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
            assert!(parse(&deep).is_none());
            assert!(parse(&format!("{}1{}", "[".repeat(20), "]".repeat(20))).is_some());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "abcDEF0123456789abcDEF0123456789";

    /// A trimmed copy of a real GIPHY search response, with one result that
    /// must be skipped for each way a result can be unusable.
    const SAMPLE: &str = r#"{
      "data": [
        {
          "type": "gif",
          "id": "JIX9t2j0ZTN9S",
          "url": "https://giphy.com/gifs/cat-kitten-computer-JIX9t2j0ZTN9S",
          "title": "Cat Typing GIF",
          "rating": "g",
          "images": {
            "original": {"height": "200", "width": "200", "size": "9437184",
              "url": "https://media0.giphy.com/media/v1.Y2lk/JIX9t2j0ZTN9S/giphy.gif?cid=abc&ep=v1_gifs_search&rid=giphy.gif&ct=g"},
            "downsized_medium": {"height": "200", "width": "200", "size": "1342177",
              "url": "https://media0.giphy.com/media/JIX9t2j0ZTN9S/giphy.gif?cid=abc&rid=giphy.gif&ct=g"},
            "downsized": {"height": "150", "width": "150", "size": 554321,
              "url": "https://media0.giphy.com/media/JIX9t2j0ZTN9S/giphy-downsized.gif?cid=abc"},
            "fixed_width_small_still": {"height": "100", "width": "100", "size": "4321",
              "url": "https://media0.giphy.com/media/JIX9t2j0ZTN9S/100w_s.gif?cid=abc&rid=100w_s.gif&ct=g"},
            "original_mp4": {"mp4": "https://media0.giphy.com/media/JIX9t2j0ZTN9S/giphy.mp4"}
          },
          "analytics": {"onload": {"url": "https://giphy-analytics.giphy.com/v2/pingback_simple?x=1"}}
        },
        {"type": "gif", "id": "../evil", "title": "bad id",
          "images": {"original": {"url": "https://media1.giphy.com/media/x/giphy.gif"},
                     "fixed_width_small_still": {"url": "https://media1.giphy.com/media/x/100w_s.gif"}}},
        {"type": "gif", "id": "Elsewhere1", "title": "off-site",
          "images": {"original": {"url": "https://evil.example/giphy.gif"},
                     "fixed_width_small_still": {"url": "https://media.giphy.com.evil.example/100w_s.gif"}}},
        {"type": "sticker", "id": "Sticker1", "title": "not a gif",
          "images": {"original": {"url": "https://i.giphy.com/s.gif"},
                     "fixed_width_small_still": {"url": "https://i.giphy.com/s_s.gif"}}},
        {"type": "gif", "id": "TooBig1", "title": "huge \u0007 one",
          "images": {"original": {"size": "99999999", "url": "https://i.giphy.com/big.gif"},
                     "fixed_width_still": {"url": "https://i.giphy.com/big_s.gif"}}}
      ],
      "pagination": {"total_count": 1830, "count": 5, "offset": 0},
      "meta": {"status": 200, "msg": "OK", "response_id": "r1"}
    }"#;

    #[test]
    fn parses_a_search_response() {
        let page = parse_response(SAMPLE).unwrap();
        assert_eq!(page.gifs.len(), 1, "{:?}", page.gifs);
        let g = &page.gifs[0];
        assert_eq!(g.id, "JIX9t2j0ZTN9S");
        assert_eq!(g.title, "Cat Typing GIF");
        assert_eq!(g.file_name(), "giphy-JIX9t2j0ZTN9S.gif");
        // Tracking query strings are gone.
        assert_eq!(g.thumb_url, "https://media0.giphy.com/media/JIX9t2j0ZTN9S/100w_s.gif");
        // The 9 MiB original is over the cap; smaller renditions follow, best first.
        assert_eq!(
            g.renditions,
            vec![
                ("https://media0.giphy.com/media/JIX9t2j0ZTN9S/giphy.gif".to_string(), Some(1342177)),
                ("https://media0.giphy.com/media/JIX9t2j0ZTN9S/giphy-downsized.gif".to_string(), Some(554321)),
            ]
        );
        assert_eq!(page.next_offset, Some(5));
    }

    #[test]
    fn the_last_page_has_no_next_and_errors_are_reported() {
        let last = r#"{"data":[],"pagination":{"total_count":5,"count":0,"offset":5},"meta":{"status":200}}"#;
        assert_eq!(parse_response(last).unwrap(), Page::default());
        let denied = r#"{"data":[],"meta":{"status":401,"msg":"No API key found in request."}}"#;
        assert!(parse_response(denied).is_err());
        assert!(parse_response("<html>").is_err());
        assert!(parse_response(r#"{"meta":{"status":200}}"#).is_err());
    }

    #[test]
    fn builds_search_and_trending_urls() {
        let u = page_url(KEY, &Query::Search(" cat & dog?=1 ".into()), "PG", 24).unwrap();
        assert_eq!(
            u,
            format!("https://api.giphy.com/v1/gifs/search?api_key={KEY}&q=cat%20%26%20dog%3F%3D1&limit=24&offset=24&rating=pg")
        );
        let t = page_url(KEY, &Query::Trending, "nc-17", 0).unwrap();
        assert_eq!(t, format!("https://api.giphy.com/v1/gifs/trending?api_key={KEY}&limit=24&offset=0&rating=pg-13"));
        // Unicode is percent-encoded byte by byte.
        assert!(page_url(KEY, &Query::Search("café".into()), "g", 0).unwrap().contains("q=caf%C3%A9&"));
        assert!(page_url(KEY, &Query::Search("   ".into()), "g", 0).is_err());
        assert!(page_url(KEY, &Query::Search("x".repeat(51)), "g", 0).is_err());
        assert!(page_url(KEY, &Query::Search("a\nb".into()), "g", 0).is_err());
        assert!(page_url(KEY, &Query::Trending, "g", MAX_OFFSET + 1).is_err());
        // A key that could break out of the query string is refused.
        for bad in ["", "short", "abc&q=x0000000", "abcdefgh ijkl", "abcdefgh#"] {
            assert!(page_url(bad, &Query::Trending, "g", 0).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_giphy_media_hosts_are_fetched() {
        for ok in [
            "https://media.giphy.com/media/x/giphy.gif",
            "https://media0.giphy.com/media/x/giphy.gif",
            "https://media4.giphy.com/media/x/giphy.gif?cid=1",
            "https://i.giphy.com/x.gif",
        ] {
            assert!(is_giphy_media_url(ok), "{ok}");
        }
        for bad in [
            "http://media.giphy.com/media/x/giphy.gif",
            "https://giphy.com/gifs/x",
            "https://api.giphy.com/v1/gifs/x",
            "https://media.giphy.com.evil.example/x.gif",
            "https://evilgiphy.com/x.gif",
            "https://user@media.giphy.com/x.gif",
            "https://media.giphy.com:8443/x.gif",
            "https://mediaX.giphy.com/x.gif",
            "https://giphy-analytics.giphy.com/v2/pingback",
        ] {
            assert!(!is_giphy_media_url(bad), "{bad}");
        }
        assert_eq!(clean_media_url("https://i.giphy.com/x.gif?cid=1#f"), "https://i.giphy.com/x.gif");
    }

    fn cfg(enabled: bool, via: GifSearchVia) -> GifSearchConfig {
        GifSearchConfig { enabled, via, provider: "giphy".into(), proxy: None }
    }

    #[test]
    fn search_is_off_by_default_and_follows_policy() {
        // Default settings: nothing may run, even with a key and host consent.
        let s = crate::settings::Settings::default();
        assert!(!s.gif_search_enabled);
        assert_eq!(s.gif_search_rating, DEFAULT_RATING);
        assert_eq!(route(&GifSearchConfig::default(), None, true, true), Err(Unavailable::Off));
        // The host's policy wins over the user's choice.
        assert_eq!(route(&cfg(true, GifSearchVia::Direct), None, false, true), Err(Unavailable::HostForbids));
        assert_eq!(route(&cfg(true, GifSearchVia::Off), None, true, true), Err(Unavailable::NoRoute));
        assert_eq!(route(&cfg(true, GifSearchVia::Host), None, true, true), Err(Unavailable::HostRoute));
        assert_eq!(route(&cfg(true, GifSearchVia::Direct), None, true, false), Err(Unavailable::NoKey));
        assert_eq!(route(&cfg(true, GifSearchVia::Direct), Some("http://p:1"), true, true), Ok(Route { proxy: None }));
        // The proxy route uses the GIF proxy, else the general proxy, else refuses.
        assert_eq!(route(&cfg(true, GifSearchVia::Proxy), None, true, true), Err(Unavailable::NoProxy));
        assert_eq!(
            route(&cfg(true, GifSearchVia::Proxy), Some(" socks5h://127.0.0.1:9050 "), true, true),
            Ok(Route { proxy: Some("socks5h://127.0.0.1:9050".into()) })
        );
        let mut c = cfg(true, GifSearchVia::Proxy);
        c.proxy = Some("http://gif-proxy:3128".into());
        assert_eq!(route(&c, Some("http://other:1"), true, true), Ok(Route { proxy: Some("http://gif-proxy:3128".into()) }));
        // A custom search URL is not a provider FreeSpeak can read.
        let mut c = cfg(true, GifSearchVia::Direct);
        c.provider = "https://example.invalid/gif?q={q}".into();
        assert_eq!(route(&c, None, true, true), Err(Unavailable::CustomProvider));
        // The old default provider name means GIPHY.
        c.provider = "off".into();
        assert!(route(&c, None, true, true).is_ok());
    }

    #[test]
    fn ratings_are_normalized() {
        assert_eq!(normalize_rating("G"), "g");
        assert_eq!(normalize_rating(" r "), "r");
        assert_eq!(normalize_rating("nc-17"), DEFAULT_RATING);
        assert_eq!(normalize_rating(""), DEFAULT_RATING);
    }

    fn tiny_gif() -> Vec<u8> {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, RgbaImage};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([10, 200, 90, 255]));
            enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(100, 1))).unwrap();
        }
        out
    }

    #[test]
    fn sending_downloads_a_verified_gif_and_steps_down_when_too_large() {
        let gif = GiphyGif {
            id: "abc".into(),
            title: String::new(),
            thumb_url: "https://i.giphy.com/s.gif".into(),
            renditions: vec![
                ("https://i.giphy.com/big.gif?cid=1".into(), None),
                ("https://evil.example/x.gif".into(), None),
                ("https://i.giphy.com/small.gif".into(), Some(10)),
            ],
        };
        let too_large = PrivateGetError { http_status: None, too_large: true, timed_out: false, detail: String::new() };
        let mut asked = Vec::new();
        let bytes = fetch_for_send_with(&gif, |u| {
            asked.push(u.to_string());
            if u.ends_with("big.gif") { Err(too_large.clone()) } else { Ok(tiny_gif()) }
        })
        .unwrap();
        assert_eq!(bytes, tiny_gif());
        // The query string was dropped and the off-site rendition never fetched.
        assert_eq!(asked, vec!["https://i.giphy.com/big.gif", "https://i.giphy.com/small.gif"]);
        // A file that only starts like a GIF is refused, as an import is.
        let mut fake = b"GIF89a".to_vec();
        fake.extend_from_slice(&[0u8; 16]);
        assert!(fetch_for_send_with(&gif, |_| Ok(fake.clone())).is_err());
        assert!(fetch_for_send_with(&gif, |_| Ok(b"<html>".to_vec())).is_err());
        // Every rendition too large: refused with the cap in the message.
        let e = fetch_for_send_with(&gif, |_| Err(too_large.clone())).unwrap_err();
        assert!(e.to_string().contains("8 MiB"));
        // A refused key is named as such.
        let denied = PrivateGetError { http_status: Some(403), too_large: false, timed_out: false, detail: String::new() };
        let e = fetch_for_send_with(&gif, |_| Err(denied.clone())).unwrap_err();
        assert!(e.to_string().contains("API key"));
    }

    #[test]
    fn the_key_is_sealed_on_disk() {
        let root = std::env::temp_dir().join(format!("fs-giphy-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(load_key(&root).unwrap(), None);
        assert!(save_key(&root, "bad key!").is_err());
        save_key(&root, &format!(" {KEY} ")).unwrap();
        assert_eq!(load_key(&root).unwrap().as_deref(), Some(KEY));
        let raw = fs::read(DataDir::new(root.clone()).giphy_key()).unwrap();
        assert!(!raw.windows(KEY.len()).any(|w| w == KEY.as_bytes()), "the key is stored in the clear");
        // Nothing about the key lands in settings.txt.
        let settings = crate::settings::Settings::default().to_text();
        assert!(!settings.contains(KEY));
        clear_key(&root).unwrap();
        assert_eq!(load_key(&root).unwrap(), None);
        let _ = fs::remove_dir_all(root);
    }

    /// A real request, only when a key is in the environment. It never
    /// prints the key.
    #[test]
    fn live_trending_when_a_key_is_present() {
        let Ok(key) = std::env::var("FREESPEAK_GIPHY_KEY") else {
            return;
        };
        let route = Route { proxy: None };
        let page = fetch_page(&route, key.trim(), &Query::Trending, "g", 0).expect("trending");
        assert!(!page.gifs.is_empty());
        let thumb = fetch_thumb(&route, &page.gifs[0].thumb_url).expect("thumbnail");
        assert!(crate::transfer::is_gif(&thumb));
    }
}
