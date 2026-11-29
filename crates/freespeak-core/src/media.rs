//! Still-image and animated-GIF decoding for in-chat previews.
//! Never executes code from the file; size-bounded RGBA only.

use std::io::Cursor;
use std::path::Path;

use image::imageops::FilterType;
use image::{AnimationDecoder, GenericImageView, ImageDecoder};

use crate::error::{Error, Result};
use crate::transfer::{is_gif, looks_like_image};

/// Longest edge, in pixels, kept for an in-chat preview.
pub const MAX_PREVIEW_DIM: u32 = 480;
/// Refuse to decode a still image whose raw pixel count would exceed this.
const MAX_PIXELS: u64 = 16_000_000;
const MAX_GIF_FRAMES: usize = 120;
/// Longest edge of a picture the app will decode at all.
pub const MAX_SOURCE_DIM: u32 = 8192;
/// Longest edge of a GIF's canvas. Every frame is drawn on a canvas this size.
const MAX_GIF_DIM: u32 = 2048;
/// Canvas pixels summed over the frames kept for one GIF.
const MAX_GIF_PIXELS_TOTAL: u64 = 96_000_000;
/// Memory one decode may ask for.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;
/// A file larger than this is not read for a preview.
pub const MAX_PREVIEW_FILE_BYTES: u64 = 32 * 1024 * 1024;

fn limits(max_dim: u32) -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(max_dim);
    l.max_image_height = Some(max_dim);
    l.max_alloc = Some(MAX_DECODE_ALLOC);
    l
}

/// Width and height from the header, without decoding any pixels.
pub fn probe(bytes: &[u8]) -> Result<(u32, u32)> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::protocol(format!("image: {e}")))?
        .into_dimensions()
        .map_err(|e| Error::protocol(format!("image: {e}")))
}

/// Decode a picture only when its header says it is a size worth decoding.
/// The size is read first, so a small file that claims a huge canvas costs nothing.
pub fn decode_checked(bytes: &[u8], max_dim: u32, max_pixels: u64) -> Result<image::DynamicImage> {
    let (w, h) = probe(bytes)?;
    if w == 0 || h == 0 || w > max_dim || h > max_dim || (w as u64).saturating_mul(h as u64) > max_pixels {
        return Err(Error::protocol("image is too large"));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::protocol(format!("image: {e}")))?;
    reader.limits(limits(max_dim));
    reader.decode().map_err(|e| Error::protocol(format!("image: {e}")))
}

#[derive(Clone, Debug)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct GifPreview {
    pub frames: Vec<(RgbaFrame, u16)>,
}

fn downscale(img: image::DynamicImage, max_dim: u32) -> image::DynamicImage {
    let (w, h) = img.dimensions();
    if w <= max_dim && h <= max_dim {
        return img;
    }
    let scale = max_dim as f32 / w.max(h) as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    img.resize(nw, nh, FilterType::Triangle)
}

fn to_frame(img: image::DynamicImage, max_dim: u32) -> RgbaFrame {
    let img = downscale(img, max_dim).into_rgba8();
    let (width, height) = img.dimensions();
    RgbaFrame {
        width,
        height,
        rgba: img.into_raw(),
    }
}

pub fn is_previewable(name: &str, prefix: &[u8]) -> bool {
    is_gif(prefix) || looks_like_image(prefix) || {
        let l = name.to_ascii_lowercase();
        l.ends_with(".png")
            || l.ends_with(".jpg")
            || l.ends_with(".jpeg")
            || l.ends_with(".webp")
            || l.ends_with(".gif")
    }
}

pub fn decode_still(bytes: &[u8], max_dim: u32) -> Result<RgbaFrame> {
    let img = decode_checked(bytes, MAX_SOURCE_DIM, MAX_PIXELS)?;
    Ok(to_frame(img, max_dim))
}

pub fn decode_gif(bytes: &[u8], max_dim: u32) -> Result<GifPreview> {
    decode_gif_frames(bytes, max_dim, MAX_GIF_FRAMES)
}

fn decode_gif_frames(bytes: &[u8], max_dim: u32, max_frames: usize) -> Result<GifPreview> {
    if !is_gif(bytes) || bytes.len() < 10 {
        return Err(Error::protocol("not a GIF"));
    }
    // The logical screen is in the header. The decoder allocates a canvas of
    // that size for every frame, so it is checked before the decoder exists.
    let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    if w == 0 || h == 0 || w > MAX_GIF_DIM || h > MAX_GIF_DIM {
        return Err(Error::protocol("gif canvas is too large"));
    }
    let by_pixels = (MAX_GIF_PIXELS_TOTAL / (w as u64 * h as u64)).max(1) as usize;
    let max_frames = max_frames.min(by_pixels);
    let mut dec = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map_err(|e| Error::protocol(format!("gif: {e}")))?;
    dec.set_limits(limits(MAX_GIF_DIM))
        .map_err(|e| Error::protocol(format!("gif: {e}")))?;
    let mut frames = Vec::new();
    for (i, frame) in dec.into_frames().enumerate() {
        if i >= max_frames {
            break;
        }
        let frame = frame.map_err(|e| Error::protocol(format!("gif frame: {e}")))?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = num
            .checked_div(den)
            .map(|ms| (ms as u16).max(20))
            .unwrap_or(100);
        let buf = frame.into_buffer();
        let dynimg = image::DynamicImage::ImageRgba8(buf);
        frames.push((to_frame(dynimg, max_dim), delay));
    }
    if frames.is_empty() {
        return Err(Error::protocol("gif has no frames"));
    }
    Ok(GifPreview { frames })
}

/// True when a GIF has more than one frame (worth animating).
pub fn gif_is_animated(bytes: &[u8]) -> bool {
    decode_gif_frames(bytes, 8, 2)
        .map(|g| g.frames.len() > 1)
        .unwrap_or(false)
}


pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| Error::protocol("rgba buffer does not match the size"))?;
    img.save(path).map_err(|e| Error::storage(format!("png: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_png() -> Vec<u8> {
        // 1x1 gray PNG.
        let mut img = image::RgbaImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgba([10, 20, 30, 255]));
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn still_png_decodes() {
        let f = decode_still(&tiny_png(), 64).unwrap();
        assert_eq!((f.width, f.height), (1, 1));
        assert_eq!(&f.rgba, &[10, 20, 30, 255]);
    }

    /// A real, valid grey PNG of the given size. It compresses to almost nothing.
    fn grey_png(w: u32, h: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        image::DynamicImage::ImageLuma8(image::GrayImage::new(w, h))
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn a_picture_is_sized_from_its_header_before_any_decode() {
        let wide = grey_png(20_000, 1);
        assert!(wide.len() < 4096, "a tiny file can claim a huge size");
        assert_eq!(probe(&wide).unwrap(), (20_000, 1));
        // Longer than any edge the app decodes.
        assert!(decode_still(&wide, MAX_PREVIEW_DIM).is_err());
        // Within the edge limit but over the pixel budget.
        assert!(decode_still(&grey_png(5_000, 5_000), MAX_PREVIEW_DIM).is_err());
        assert!(decode_checked(&grey_png(64, 64), 32, 1_000_000).is_err());
        assert!(decode_still(&grey_png(640, 480), MAX_PREVIEW_DIM).is_ok());
        assert!(decode_still(&tiny_png(), MAX_PREVIEW_DIM).is_ok());
        // A header with nothing behind it is refused too.
        assert!(decode_still(&wide[..40], MAX_PREVIEW_DIM).is_err());
    }

    #[test]
    fn a_gif_with_a_huge_canvas_is_refused_from_the_header() {
        // A 40-byte file can claim a 65535 by 65535 canvas.
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&0xFFFFu16.to_le_bytes());
        gif.extend_from_slice(&0xFFFFu16.to_le_bytes());
        gif.extend_from_slice(&[0, 0, 0, 0x3B]);
        assert!(decode_gif(&gif, MAX_PREVIEW_DIM).is_err());
        assert!(!gif_is_animated(&gif));
        let mut zero = b"GIF89a".to_vec();
        zero.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x3B]);
        assert!(decode_gif(&zero, MAX_PREVIEW_DIM).is_err());
        assert!(decode_gif(b"GIF89a", MAX_PREVIEW_DIM).is_err());
    }
}
