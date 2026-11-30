//! Default and custom avatars.
//!
//! Built-in avatars are generated locally and deterministically from a member's
//! signature-key fingerprint (a pixel mascot with a palette and markings).
//! They are not derived from the display name, so a rename does not leak
//! identity and defaults do not need to be distributed.
//!
//! A custom upload is cropped to a circle, downscaled, and re-encoded as PNG
//! on this device so EXIF and other metadata never leave the machine. The PNG
//! is then sent as an MLS application payload (type 3) so only group members
//! can read it. The host-as-relay never sees the plaintext.

use crate::crc32::crc32;
use crate::error::{Error, Result};
use crate::identity;
use crate::protocol;

/// Output size of every stored avatar, in pixels.
pub const AVATAR_PX: u32 = 128;
/// Cap on a custom source file before decode.
pub const MAX_SRC_BYTES: usize = protocol::MAX_AVATAR_SRC_BYTES;
/// Cap on the re-encoded PNG we will store or send.
pub const MAX_PNG_BYTES: usize = 128 * 1024;

const PNG_SIG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Render the default avatar for a fingerprint string (`ABCD EF01 ...` or raw hex).
/// The same fingerprint always yields the same PNG bytes.
pub fn default_png(fingerprint: &str) -> Result<Vec<u8>> {
    encode_png(&default_rgba(fingerprint), AVATAR_PX, AVATAR_PX)
}

/// The default avatar as straight RGBA, for callers that draw it directly.
pub fn default_rgba(fingerprint: &str) -> Vec<u8> {
    mascot_rgba(&seed_from_fingerprint(fingerprint))
}

/// Decode a PNG/JPEG/WebP (or other format `image` supports), center-crop to a
/// square, downscale to [`AVATAR_PX`], apply a circular alpha mask, and
/// re-encode as a fresh PNG. This strips EXIF and other metadata.
pub fn prepare_custom(src: &[u8]) -> Result<Vec<u8>> {
    prepare_picture(src, true)
}

/// A hub icon fills its square rail tile. Decode with a bounded pixel budget.
pub fn prepare_hub_icon(src: &[u8]) -> Result<Vec<u8>> {
    prepare_picture(src, false)
}

fn prepare_picture(src: &[u8], circular: bool) -> Result<Vec<u8>> {
    if src.is_empty() {
        return Err(Error::protocol("avatar file is empty"));
    }
    if src.len() > MAX_SRC_BYTES {
        return Err(Error::protocol(format!(
            "avatar source is {} bytes; the limit is {MAX_SRC_BYTES}",
            src.len()
        )));
    }
    let img = crate::media::decode_checked(src, 4096, 16_000_000)
        .map_err(|e| Error::protocol(format!("could not decode avatar image: {e}")))?;
    let (w, h) = img.dimensions_safe();
    if w == 0 || h == 0 {
        return Err(Error::protocol("avatar image has no pixels"));
    }
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = img.crop_imm(x, y, side, side);
    let resized = cropped.resize_exact(
        AVATAR_PX,
        AVATAR_PX,
        image::imageops::FilterType::Triangle,
    );
    let mut rgba = resized.to_rgba8();
    if circular { apply_circle(rgba.as_mut()); }
    let png = encode_png(rgba.as_raw(), AVATAR_PX, AVATAR_PX)?;
    if png.len() > MAX_PNG_BYTES {
        return Err(Error::protocol("re-encoded avatar is too large"));
    }
    Ok(png)
}

/// Largest edge of anything shown as an avatar.
const MAX_AVATAR_SOURCE_DIM: u32 = 1024;

/// An avatar another member sent: a PNG of exactly the size every sender produces.
/// Checked from the header, before anything is decoded or written to disk.
pub fn acceptable_received(png: &[u8]) -> bool {
    is_png(png)
        && png.len() <= MAX_PNG_BYTES
        && crate::media::probe(png).is_ok_and(|(w, h)| w == AVATAR_PX && h == AVATAR_PX)
}

/// True if `bytes` start with a PNG signature.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && &bytes[..8] == PNG_SIG
}


/// The width and height of the picture in the file at `path`, read from its header only
/// (the chat sizes a received picture before it is decoded).
pub fn picture_size(path: &std::path::Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok()
}

/// Decode a PNG (or other `image`-supported format) to RGBA8 for the GUI.
pub fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    // Never hand the GUI a picture larger than a texture can be: a tiny PNG
    // can claim a huge size, and an oversized texture upload aborts the app.
    let img = crate::media::decode_checked(bytes, MAX_AVATAR_SOURCE_DIM, 4_000_000)?.to_rgba8();
    let (w, h) = image::GenericImageView::dimensions(&img);
    Ok((w, h, img.into_raw()))
}

/// Cache file name for a fingerprint, always `.png`.
pub fn cache_file_name(fingerprint: &str) -> String {
    let hex: String = fingerprint
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let hex = if hex.is_empty() { "unknown".into() } else { hex };
    format!("{hex}.png")
}

fn seed_from_fingerprint(fingerprint: &str) -> [u8; 32] {
    let hex: String = fingerprint
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    if hex.len() >= 64 {
        let mut out = [0u8; 32];
        for i in 0..32 {
            out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
        out
    } else {
        identity::sha256(fingerprint.as_bytes()).unwrap_or([0u8; 32])
    }
}

/// Dark field, bright body, and a complementary mark. Each palette has enough
/// value contrast to distinguish the body from the field on a small tile.
const MASCOT_PALETTES: [[u32; 3]; 8] = [
    [0x17294b, 0x84caf9, 0xffd18b],
    [0x47304f, 0xedb9fc, 0xfce18b],
    [0x183f38, 0x95ebc0, 0xffd798],
    [0x49332b, 0xffbd87, 0xffeca9],
    [0x492d41, 0xffa9bf, 0xbce8f0],
    [0x28385b, 0xc1bbff, 0x91ebc9],
    [0x343827, 0xe7df82, 0xfab3a1],
    [0x234050, 0x9be3ea, 0xffafbf],
];

/// Keep each palette's hue and contrast while giving fingerprints their own shades.
fn mascot_shade(base: u32, r: u8, g: u8, b: u8) -> u32 {
    let [_, red, green, blue] = base.to_be_bytes();
    let vary = |channel: u8, value: u8| {
        let offset = (value >> 4) as i8 - 8;
        channel.saturating_add_signed(offset)
    };
    u32::from_be_bytes([0, vary(red, r), vary(green, g), vary(blue, b)])
}

/// Draw on a coarse grid so the shapes, eyes and markings survive a 24px
/// tile. All decisions use integer geometry and key-derived bytes.
fn mascot_rgba(seed: &[u8; 32]) -> Vec<u8> {
    const GRID: u32 = 16;
    const CELL: u32 = AVATAR_PX / GRID;
    let family = seed[0] % 6;
    let [field, body, accent] = MASCOT_PALETTES[seed[1] as usize % MASCOT_PALETTES.len()];
    let field = mascot_shade(field, seed[10], seed[11], seed[12]);
    let body = mascot_shade(body, seed[13], seed[14], seed[15]);
    let accent = mascot_shade(accent, seed[16], seed[17], seed[18]);
    let eyes_at = 7 + u32::from(seed[5] & 1);
    let eyes_apart = if seed[6] & 1 == 0 { (5, 9) } else { (4, 10) };
    let horizon_at = 10 + u32::from(seed[7] % 3);
    let pale = 0xfff4df;
    let ink = 0x17202d;
    let horizon = field - (field & 0xf8f8f8) / 8 + (body & 0xf8f8f8) / 8;
    let mut rgba = vec![0; (AVATAR_PX * AVATAR_PX * 4) as usize];
    for y in 0..GRID {
        for x in 0..GRID {
            let (xx, yy) = (x as i32, y as i32);
            let dx = (2 * xx - 15).abs();
            let dy = (2 * yy - 15).abs();
            let solid = match family {
                // Moth: two broad wings that taper away from the head.
                0 => (dx + 2 * dy <= 21 && y >= 5 && (dx >= 3 || y <= 10))
                    || ((6..=9).contains(&x) && (3..=6).contains(&y)),
                // Sprout: a round seedling and two offset leaves.
                1 => dx * dx + (2 * yy - 19).pow(2) <= 108
                    || ((4..=7).contains(&x) && (4..=6).contains(&y))
                    || ((7..=11).contains(&x) && (2..=4).contains(&y))
                    || (x == 8 && (3..=7).contains(&y)),
                // Owl: broad wings and raised ear tufts.
                2 => (dx * dx + (2 * yy - 18).pow(2) <= 117)
                    || (matches!(x, 3 | 4 | 11 | 12) && (3..=6).contains(&y)),
                // Signal bot: boxy shoulders and an antenna.
                3 => ((3..=12).contains(&x) && (5..=11).contains(&y))
                    || ((5..=10).contains(&x) && y == 12)
                    || ((7..=8).contains(&x) && (3..=4).contains(&y)),
                // Jelly: rounded cap with a scalloped hem.
                4 => (dx * dx + (2 * yy - 15).pow(2) <= 124 && y <= 10)
                    || (matches!(x, 4 | 5 | 7 | 8 | 10 | 11) && (10..=12).contains(&y)),
                // Kite: angular, with the tip and tail on opposite ends.
                _ => dx + (2 * yy - 14).abs() <= 13 || (x == 8 && (11..=13).contains(&y)),
            };
            let color = if !solid {
                // One broad backdrop stripe and a high-contrast small star.
                let star_x = if seed[2] & 1 == 0 { 3 } else { 12 };
                if x == star_x && y == 4 {
                    accent
                } else if y >= horizon_at {
                    horizon
                } else {
                    field
                }
            } else if y == eyes_at && (x == eyes_apart.0 || x == eyes_apart.0 + 1 || x == eyes_apart.1 || x == eyes_apart.1 + 1) {
                ink
            } else if y + 1 == eyes_at && (x == eyes_apart.0 || x == eyes_apart.1 + 1) {
                pale
            } else if y == 9 && matches!(x, 7 | 8) {
                if seed[3] & 1 == 0 { ink } else { accent }
            } else if (y == 10 && matches!(x, 4 | 11))
                || (seed[4] & 1 == 1 && y == 5 && matches!(x, 7 | 8))
            {
                accent
            } else {
                body
            };
            let [_, r, g, b] = color.to_be_bytes();
            fill_cell(&mut rgba, x * CELL, y * CELL, CELL, &[r, g, b, 255]);
        }
    }
    apply_circle(&mut rgba);
    rgba
}

fn fill_cell(px: &mut [u8], x: u32, y: u32, size: u32, color: &[u8; 4]) {
    let w = AVATAR_PX;
    for dy in 0..size {
        for dx in 0..size {
            let xx = x + dx;
            let yy = y + dy;
            if xx >= w || yy >= w {
                continue;
            }
            let i = ((yy * w + xx) * 4) as usize;
            px[i..i + 4].copy_from_slice(color);
        }
    }
}

fn apply_circle(px: &mut [u8]) {
    let w = AVATAR_PX as i32;
    let r = (w as f32) / 2.0 - 0.5;
    let cx = (w as f32) / 2.0 - 0.5;
    let cy = cx;
    for y in 0..w {
        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let i = ((y * w + x) * 4) as usize;
            if d > r + 1.0 {
                px[i + 3] = 0;
            } else if d > r - 1.0 {
                // Soft edge.
                let a = ((r + 1.0 - d) / 2.0).clamp(0.0, 1.0);
                px[i + 3] = (px[i + 3] as f32 * a) as u8;
            }
        }
    }
}

/// Uncompressed PNG (zlib stored blocks). No ancillary chunks, so no EXIF.
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return Err(Error::protocol("rgba length does not match dimensions"));
    }
    let mut raw = Vec::with_capacity((width as usize + 1) * height as usize * 4);
    for row in 0..height as usize {
        raw.push(0); // filter None
        let start = row * width as usize * 4;
        raw.extend_from_slice(&rgba[start..start + width as usize * 4]);
    }
    let idat = zlib_store(&raw);
    let mut out = Vec::with_capacity(8 + 25 + idat.len() + 12 + 12);
    out.extend_from_slice(PNG_SIG);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &idat);
    write_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

fn write_chunk(out: &mut Vec<u8>, typ: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(typ);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(typ);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// zlib wrapper around deflate stored (uncompressed) blocks.
fn zlib_store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + data.len() + 5 * (1 + data.len() / 65535) + 4);
    out.extend_from_slice(&[0x78, 0x01]); // CMF/FLG, no dict, low compression
    let mut offset = 0;
    while offset < data.len() {
        let remaining = data.len() - offset;
        let n = remaining.min(65535);
        let last = offset + n == data.len();
        out.push(if last { 0x01 } else { 0x00 });
        let n16 = n as u16;
        out.extend_from_slice(&n16.to_le_bytes());
        out.extend_from_slice((!n16).to_le_bytes().as_ref());
        out.extend_from_slice(&data[offset..offset + n]);
        offset += n;
    }
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

/// Helper so we can compile against `image` 0.25 (`DynamicImage` dimensions).
trait Dims {
    fn dimensions_safe(&self) -> (u32, u32);
}

impl Dims for image::DynamicImage {
    fn dimensions_safe(&self) -> (u32, u32) {
        image::GenericImageView::dimensions(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;

    #[test]
    fn default_is_deterministic_png_and_independent_of_name() {
        let fp = "ABCD EF01 2345 6789 0000 1111 2222 3333 4444 5555 6666 7777 8888 9999 AAAA BBBB";
        let a = default_png(fp).unwrap();
        let b = default_png(fp).unwrap();
        assert_eq!(a, b);
        assert!(is_png(&a));
        assert!(a.len() > 100);
        assert!(a.len() < MAX_PNG_BYTES);
        // Grouping and case must not change the image.
        let compact = fp.replace(' ', "").to_ascii_lowercase();
        assert_eq!(a, default_png(&compact).unwrap());
        let other = default_png("FFFF EF01 2345 6789 0000 1111 2222 3333 4444 5555 6666 7777 8888 9999 AAAA BBBB")
            .unwrap();
        assert_ne!(a, other);
    }

    #[test]
    fn every_mascot_has_a_distinct_silhouette_at_tile_size() {
        let mut silhouettes = std::collections::HashSet::new();
        for family in 0..6 {
            let mut seed = [0u8; 32];
            seed[0] = family;
            let rgba = image::RgbaImage::from_raw(AVATAR_PX, AVATAR_PX, mascot_rgba(&seed)).unwrap();
            let tile = image::imageops::resize(&rgba, 24, 24, image::imageops::FilterType::Triangle);
            let silhouette: Vec<_> = tile.pixels().map(|p| p[3] > 200 && p[2] > 150).collect();
            assert!(silhouette.iter().filter(|&&solid| solid).count() > 90);
            assert!(silhouettes.insert(silhouette), "mascot {family} needs its own silhouette");
            assert_eq!(tile.get_pixel(0, 0)[3], 0);
        }
    }

    #[test]
    fn defaults_stay_distinct_in_a_large_hub_fixture() {
        let mut rendered = std::collections::HashSet::new();
        for member in 0_u32..512 {
            let fingerprint = identity::sha256(&member.to_be_bytes()).unwrap();
            let pixels = mascot_rgba(&fingerprint);
            let rgba = image::RgbaImage::from_raw(AVATAR_PX, AVATAR_PX, pixels).unwrap();
            let tile = image::imageops::resize(&rgba, 24, 24, image::imageops::FilterType::Triangle);
            assert!(rendered.insert(identity::sha256(tile.as_raw()).unwrap()), "duplicate tile for member {member}");
        }
    }

    #[test]
    fn default_pixel_and_png_paths_match() {
        let fingerprint = "ABCD EF01 2345 6789 0000 1111 2222 3333 4444 5555 6666 7777 8888 9999 AAAA BBBB";
        let png = default_png(fingerprint).unwrap();
        let (w, h, pixels) = decode_rgba(&png).unwrap();
        assert_eq!((w, h), (AVATAR_PX, AVATAR_PX));
        assert_eq!(pixels, default_rgba(fingerprint));
    }

    #[test]
    fn prepare_custom_roundtrip_png_strips_size_and_is_circle() {
        // A 40x20 opaque red rectangle — will be cropped to 20x20 then scaled.
        let mut src = [255u8, 0, 0, 255].repeat(40 * 20);
        // Paint the right half blue so a left-origin crop would be wrong;
        // center crop of 20x20 starting at x=10 should include both colors.
        for y in 0..20 {
            for x in 25..40 {
                let i = (y * 40 + x) * 4;
                src[i] = 0;
                src[i + 2] = 255;
            }
        }
        let src_png = encode_png(&src, 40, 20).unwrap();
        let out = prepare_custom(&src_png).unwrap();
        assert!(is_png(&out));
        assert!(out.len() < src_png.len() * 20 || out.len() < MAX_PNG_BYTES);
        // Corners of the output must be transparent (circle mask).
        let decoded = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(GenericImageView::dimensions(&decoded), (AVATAR_PX, AVATAR_PX));
        let corner = GenericImageView::get_pixel(&decoded, 0, 0);
        assert_eq!(corner[3], 0, "corner should be transparent");
        let mid = GenericImageView::get_pixel(&decoded, AVATAR_PX / 2, AVATAR_PX / 2);
        assert_eq!(mid[3], 255, "center should be opaque");
    }

    #[test]
    fn cache_file_name_is_fingerprint_hex() {
        assert_eq!(
            cache_file_name("AB CD"),
            "abcd.png"
        );
    }

    #[test]
    fn reject_oversize_source() {
        let big = vec![0u8; MAX_SRC_BYTES + 1];
        assert!(prepare_custom(&big).is_err());
    }

    #[test]
    fn a_received_avatar_must_be_the_size_every_sender_makes() {
        let good = default_png("AB:CD").unwrap();
        assert!(acceptable_received(&good));

        // A tiny PNG that claims 20000 by 1 used to reach the texture upload and abort the app.
        let mut wide = Vec::new();
        image::DynamicImage::ImageLuma8(image::GrayImage::new(20_000, 1))
            .write_to(&mut std::io::Cursor::new(&mut wide), image::ImageFormat::Png)
            .unwrap();
        assert!(wide.len() <= MAX_PNG_BYTES && is_png(&wide));
        assert!(!acceptable_received(&wide));
        assert!(decode_rgba(&wide).is_err());

        assert!(!acceptable_received(b"not a png"));
        assert!(!acceptable_received(&[]));
        let other = encode_png(&[0u8; 64 * 64 * 4], 64, 64).unwrap();
        assert!(!acceptable_received(&other));
    }
}
