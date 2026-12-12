//! Tiny JSON object helper for the local bot API. Not a general parser.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(JsonObj),
}

pub type JsonObj = BTreeMap<String, Json>;

impl Json {
    pub fn obj(pairs: Vec<(&str, Json)>) -> Self {
        let mut m = BTreeMap::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v);
        }
        Json::Obj(m)
    }
    pub fn s(v: impl Into<String>) -> Self {
        Json::Str(v.into())
    }
    pub fn n(v: i64) -> Self {
        Json::Num(v)
    }
    pub fn b(v: bool) -> Self {
        Json::Bool(v)
    }

    pub fn encode(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(true) => "true".into(),
            Json::Bool(false) => "false".into(),
            Json::Num(n) => n.to_string(),
            Json::Float(n) => n.to_string(),
            Json::Str(s) => format!("\"{}\"", escape(s)),
            Json::Arr(a) => {
                let inner: Vec<_> = a.iter().map(|v| v.encode()).collect();
                format!("[{}]", inner.join(","))
            }
            Json::Obj(o) => {
                let inner: Vec<_> = o
                    .iter()
                    .map(|(k, v)| format!("\"{}\":{}", escape(k), v.encode()))
                    .collect();
                format!("{{{}}}", inner.join(","))
            }
        }
    }

    pub fn parse(s: &str) -> Option<Json> {
        let s = s.trim();
        // The parser recurses once per nesting level. Refuse deep input first.
        if nesting(s) > MAX_DEPTH {
            return None;
        }
        let (v, rest) = parse_value(s)?;
        if rest.trim().is_empty() {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_obj(&self) -> Option<&JsonObj> {
        match self {
            Json::Obj(o) => Some(o),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&Vec<Json>> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn get<'a>(&'a self, k: &str) -> Option<&'a Json> {
        self.as_obj()?.get(k)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Num(n) => Some(*n),
            Json::Float(n) => Some(*n as i64),
            _ => None,
        }
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Deepest nesting of arrays and objects the API accepts.
const MAX_DEPTH: usize = 48;

/// How deeply arrays and objects nest, ignoring brackets inside strings.
fn nesting(s: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for b in s.bytes() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

fn parse_value(s: &str) -> Option<(Json, &str)> {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix("null") {
        return Some((Json::Null, rest));
    }
    if let Some(rest) = s.strip_prefix("true") {
        return Some((Json::Bool(true), rest));
    }
    if let Some(rest) = s.strip_prefix("false") {
        return Some((Json::Bool(false), rest));
    }
    if s.starts_with('"') {
        let (st, rest) = parse_string(s)?;
        return Some((Json::Str(st), rest));
    }
    if s.starts_with('[') {
        return parse_arr(s);
    }
    if s.starts_with('{') {
        return parse_obj(s);
    }
    parse_num(s)
}

/// The four hex digits at `at`, as a number.
fn hex4(b: &[u8], at: usize) -> Option<u32> {
    let digits = b.get(at..at + 4)?;
    digits.iter().try_fold(0u32, |n, d| Some(n * 16 + char::from(*d).to_digit(16)?))
}

fn parse_string(s: &str) -> Option<(String, &str)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    let mut out = String::new();
    while i < b.len() {
        match b[i] {
            b'"' => return Some((out, &s[i + 1..])),
            b'\\' if i + 1 < b.len() => {
                i += 1;
                match b[i] {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hi = hex4(b, i + 1)?;
                        i += 4;
                        let cp = if (0xD800..0xDC00).contains(&hi) {
                            // Outside the first plane (an emoji, say) JSON writes two escapes,
                            // a high and a low surrogate; Python's json.dumps does by default.
                            if b.get(i + 1) != Some(&b'\\') || b.get(i + 2) != Some(&b'u') {
                                return None;
                            }
                            let lo = hex4(b, i + 3)?;
                            if !(0xDC00..0xE000).contains(&lo) {
                                return None;
                            }
                            i += 6;
                            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                        } else {
                            hi
                        };
                        // A lone surrogate is no character.
                        out.push(char::from_u32(cp)?);
                    }
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    // Not an escape JSON has: refused rather than guessed at.
                    _ => return None,
                }
                i += 1;
            }
            _ => {
                // A whole character, not a byte: text outside ASCII is
                // several bytes, and taking them one by one garbled it.
                let c = s[i..].chars().next()?;
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    None
}

fn parse_num(s: &str) -> Option<(Json, &str)> {
    let mut end = 0;
    let b = s.as_bytes();
    if end < b.len() && (b[end] == b'-' || b[end] == b'+') {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    let mut float = false;
    if end < b.len() && b[end] == b'.' {
        float = true;
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
        }
    }
    if end == 0 || (end == 1 && !b[0].is_ascii_digit()) {
        return None;
    }
    let tok = &s[..end];
    if float {
        Some((Json::Float(tok.parse().ok()?), &s[end..]))
    } else {
        Some((Json::Num(tok.parse().ok()?), &s[end..]))
    }
}

fn parse_arr(s: &str) -> Option<(Json, &str)> {
    let mut rest = s.strip_prefix('[')?;
    let mut out = Vec::new();
    rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix(']') {
        return Some((Json::Arr(out), r));
    }
    loop {
        let (v, r) = parse_value(rest)?;
        out.push(v);
        rest = r.trim_start();
        if let Some(r) = rest.strip_prefix(']') {
            return Some((Json::Arr(out), r));
        }
        rest = rest.strip_prefix(',')?.trim_start();
    }
}

fn parse_obj(s: &str) -> Option<(Json, &str)> {
    let mut rest = s.strip_prefix('{')?;
    let mut out = JsonObj::new();
    rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix('}') {
        return Some((Json::Obj(out), r));
    }
    loop {
        let (k, r) = parse_string(rest.trim_start())?;
        rest = r.trim_start().strip_prefix(':')?.trim_start();
        let (v, r) = parse_value(rest)?;
        out.insert(k, v);
        rest = r.trim_start();
        if let Some(r) = rest.strip_prefix('}') {
            return Some((Json::Obj(out), r));
        }
        rest = rest.strip_prefix(',')?.trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let j = Json::obj(vec![
            ("op", Json::s("send")),
            ("room_id", Json::n(1)),
            ("ok", Json::b(true)),
        ]);
        let enc = j.encode();
        let back = Json::parse(&enc).unwrap();
        assert_eq!(back.get("op").and_then(|v| v.as_str()), Some("send"));
        assert_eq!(back.get("room_id").and_then(|v| v.as_i64()), Some(1));
    }

    #[test]
    fn text_outside_ascii_arrives_as_written() {
        let j = Json::parse("{\"text\":\"Grüße, 世界 🎉 \\u00e9\"}").unwrap();
        assert_eq!(j, Json::obj(vec![("text", Json::s("Grüße, 世界 🎉 é"))]));
        assert!(Json::parse("\"bad \\q escape\"").is_none());
    }

    #[test]
    fn an_escaped_emoji_is_two_surrogates_and_a_lone_one_is_refused() {
        // What Python's json.dumps writes for "hi 😀" by default.
        let j = Json::parse("{\"text\":\"hi \\ud83d\\ude00!\"}").unwrap();
        assert_eq!(j, Json::obj(vec![("text", Json::s("hi 😀!"))]));
        assert!(Json::parse("\"\\ud83d\"").is_none());
        assert!(Json::parse("\"\\ude00\"").is_none());
        assert!(Json::parse("\"\\ud83d\\u0041\"").is_none());
        assert!(Json::parse("\"\\u00g1\"").is_none());
    }

    #[test]
    fn deep_nesting_is_refused_without_recursing() {
        let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(Json::parse(&deep).is_none());
        // Brackets inside a string do not count.
        let s = format!("\"{}\"", "[".repeat(1000));
        assert!(Json::parse(&s).is_some());
        assert!(Json::parse("[[[1]]]").is_some());
    }
}
