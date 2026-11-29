//! In-house RFC 4648 base64 (with padding). Used for invite strings.

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() {
        let remaining = data.len() - i;
        let b0 = data[i];
        let b1 = if remaining > 1 { data[i + 1] } else { 0 };
        let b2 = if remaining > 2 { data[i + 2] } else { 0 };
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if remaining > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if remaining > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

pub fn decode(input: &str) -> Result<Vec<u8>, &'static str> {
    let s: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if !s.is_ascii() {
        return Err("non-ascii base64");
    }
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length not a multiple of 4");
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let mut vals = [0u8; 4];
        let mut pads = 0;
        for i in 0..4 {
            vals[i] = match chunk[i] {
                b'=' => {
                    pads += 1;
                    0
                }
                b => decode_char(b).ok_or("invalid base64 character")?,
            };
        }
        if pads > 2 {
            return Err("too much base64 padding");
        }
        let triple =
            ((vals[0] as u32) << 18) | ((vals[1] as u32) << 12) | ((vals[2] as u32) << 6) | (vals[3] as u32);
        out.push(((triple >> 16) & 0xFF) as u8);
        if pads < 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if pads < 1 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn decode_char(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for data in [b"" as &[u8], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0, 1, 2, 255, 19]]
        {
            let enc = encode(data);
            let dec = decode(&enc).expect("decode");
            assert_eq!(dec, data, "failed on {enc}");
        }
        assert_eq!(encode(b"Man"), "TWFu");
        assert_eq!(decode("TWF\nu").unwrap(), b"Man");
    }
}
