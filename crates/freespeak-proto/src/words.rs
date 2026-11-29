//! Lines of words, the way FreeSpeak's readable files are written: words
//! separated by spaces, `key=value` for named ones, and double quotes for
//! text with spaces (escapes inside: quote, backslash, `n` and `t` after a
//! backslash). Host-bot rules and the Home file use it.

use crate::error::{Error, Result};

/// One word of a line: `key=value` or a bare value.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub key: Option<String>,
    pub value: String,
}

/// Split a line into words. Quotes group text with spaces.
pub fn split_words(line: &str) -> Result<Vec<Word>> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            return Ok(out);
        }
        let mut key = None;
        let mut value = String::new();
        let mut quoted_any = false;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            if c == '"' {
                chars.next();
                quoted_any = true;
                loop {
                    match chars.next() {
                        None => return Err(Error::protocol("a quote is not closed")),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => value.push('\n'),
                            Some('t') => value.push('\t'),
                            Some(c) => value.push(c),
                            None => return Err(Error::protocol("a quote is not closed")),
                        },
                        Some(c) => value.push(c),
                    }
                }
                continue;
            }
            chars.next();
            if c == '=' && key.is_none() && !quoted_any && !value.is_empty() {
                key = Some(std::mem::take(&mut value));
                continue;
            }
            value.push(c);
        }
        out.push(Word { key, value });
    }
}

/// A value written so [`split_words`] reads it back the same.
pub fn quote(s: &str) -> String {
    let plain = !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\\' | '='));
    if plain {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

