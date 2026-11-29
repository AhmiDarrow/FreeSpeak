//! Drawing the mouse pointer into a captured picture. The system delivers
//! the pointer apart from the desktop, in one of three forms.

/// One bit a pixel: an AND mask on top of an XOR mask, so `height` is double.
pub const MONOCHROME: u32 = 1;
/// Four bytes a pixel, blue-green-red-alpha, blended by its alpha.
pub const COLOR: u32 = 2;
/// Four bytes a pixel; alpha 0 replaces the pixel, alpha 255 inverts it by the colour.
pub const MASKED_COLOR: u32 = 4;

/// The largest pointer side that is drawn. Real pointers are far smaller.
const MAX_SIDE: usize = 512;

/// A pointer shape as the system delivered it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub kind: u32,
    pub width: usize,
    /// Rows in `data`. For `MONOCHROME` the picture is half of this.
    pub height: usize,
    /// Bytes in one row of `data`.
    pub pitch: usize,
    pub data: Vec<u8>,
}

impl Pointer {
    /// True when the shape's numbers fit its data, so drawing cannot read outside it.
    fn usable(&self) -> bool {
        let row = match self.kind {
            MONOCHROME => self.width.div_ceil(8),
            COLOR | MASKED_COLOR => self.width * 4,
            _ => return false,
        };
        self.width > 0
            && self.height > 0
            && self.width <= MAX_SIDE
            && self.height <= MAX_SIDE * 2
            && self.pitch >= row
            && self.data.len() >= self.pitch * (self.height - 1) + row
            && (self.kind != MONOCHROME || self.height.is_multiple_of(2))
    }
}

/// Draw `p` into a blue-green-red-alpha picture of `w` by `h`, with the
/// shape's top-left corner at (`x`, `y`). Parts outside the picture are cut off.
pub fn draw_pointer(bgra: &mut [u8], w: usize, h: usize, p: &Pointer, x: i32, y: i32) {
    if !p.usable() || bgra.len() < w * h * 4 {
        return;
    }
    let rows = if p.kind == MONOCHROME { p.height / 2 } else { p.height };
    for py in 0..rows {
        let dy = y as i64 + py as i64;
        if dy < 0 || dy >= h as i64 {
            continue;
        }
        for px in 0..p.width {
            let dx = x as i64 + px as i64;
            if dx < 0 || dx >= w as i64 {
                continue;
            }
            let at = (dy as usize * w + dx as usize) * 4;
            let dst = &mut bgra[at..at + 3];
            match p.kind {
                MONOCHROME => {
                    let bit = 0x80u8 >> (px % 8);
                    let and = p.data[py * p.pitch + px / 8] & bit != 0;
                    let xor = p.data[(py + rows) * p.pitch + px / 8] & bit != 0;
                    for c in dst {
                        *c = (if and { *c } else { 0 }) ^ (if xor { 0xff } else { 0 });
                    }
                }
                COLOR => {
                    let s = &p.data[py * p.pitch + px * 4..py * p.pitch + px * 4 + 4];
                    let a = s[3] as u32;
                    for (c, v) in dst.iter_mut().zip(s) {
                        *c = ((*v as u32 * a + *c as u32 * (255 - a) + 127) / 255) as u8;
                    }
                }
                _ => {
                    let s = &p.data[py * p.pitch + px * 4..py * p.pitch + px * 4 + 4];
                    for (c, v) in dst.iter_mut().zip(s) {
                        *c = if s[3] == 0 { *v } else { *c ^ *v };
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(w: usize, h: usize) -> Vec<u8> {
        [100u8, 100, 100, 255].repeat(w * h)
    }

    fn px(pic: &[u8], w: usize, x: usize, y: usize) -> [u8; 3] {
        let i = (y * w + x) * 4;
        [pic[i], pic[i + 1], pic[i + 2]]
    }

    #[test]
    fn a_colour_pointer_is_blended_by_its_alpha() {
        let p = Pointer {
            kind: COLOR,
            width: 2,
            height: 1,
            pitch: 8,
            data: vec![10, 20, 30, 255, 200, 200, 200, 0],
        };
        let mut pic = grey(4, 4);
        draw_pointer(&mut pic, 4, 4, &p, 1, 2);
        assert_eq!(px(&pic, 4, 1, 2), [10, 20, 30]);
        assert_eq!(px(&pic, 4, 2, 2), [100, 100, 100], "a clear pixel changes nothing");
        assert_eq!(px(&pic, 4, 0, 2), [100, 100, 100]);
        assert_eq!(pic[(2 * 4 + 1) * 4 + 3], 255, "alpha of the picture stays");
    }

    #[test]
    fn a_masked_pointer_replaces_or_inverts() {
        let p = Pointer {
            kind: MASKED_COLOR,
            width: 2,
            height: 1,
            pitch: 8,
            data: vec![1, 2, 3, 0, 255, 255, 255, 255],
        };
        let mut pic = grey(2, 1);
        draw_pointer(&mut pic, 2, 1, &p, 0, 0);
        assert_eq!(px(&pic, 2, 0, 0), [1, 2, 3]);
        assert_eq!(px(&pic, 2, 1, 0), [155, 155, 155]);
    }

    #[test]
    fn a_one_bit_pointer_uses_both_masks() {
        // Four pixels: black, white, unchanged, inverted.
        let p = Pointer { kind: MONOCHROME, width: 4, height: 2, pitch: 1, data: vec![0b0011_0000, 0b0101_0000] };
        let mut pic = grey(4, 1);
        draw_pointer(&mut pic, 4, 1, &p, 0, 0);
        assert_eq!(px(&pic, 4, 0, 0), [0, 0, 0]);
        assert_eq!(px(&pic, 4, 1, 0), [255, 255, 255]);
        assert_eq!(px(&pic, 4, 2, 0), [100, 100, 100]);
        assert_eq!(px(&pic, 4, 3, 0), [155, 155, 155]);
    }

    #[test]
    fn a_pointer_over_the_edge_or_with_bad_numbers_is_safe() {
        let p = Pointer { kind: COLOR, width: 2, height: 2, pitch: 8, data: [9u8, 9, 9, 255].repeat(4) };
        let mut pic = grey(3, 3);
        for (x, y) in [(-1, -1), (2, 2), (-5, 0), (0, 7), (i32::MAX, i32::MIN)] {
            draw_pointer(&mut pic, 3, 3, &p, x, y);
        }
        assert_eq!(px(&pic, 3, 0, 0), [9, 9, 9]);
        assert_eq!(px(&pic, 3, 2, 2), [9, 9, 9]);
        assert_eq!(px(&pic, 3, 1, 1), [100, 100, 100]);
        let before = pic.clone();
        // Data shorter than the shape says, an unknown kind, an odd one-bit height, a huge side.
        for bad in [
            Pointer { data: vec![0; 15], ..p.clone() },
            Pointer { kind: 3, ..p.clone() },
            Pointer { kind: MONOCHROME, width: 8, height: 3, pitch: 1, data: vec![0; 3] },
            Pointer { width: 100_000, ..p.clone() },
            Pointer { pitch: 4, ..p.clone() },
            Pointer::default(),
        ] {
            draw_pointer(&mut pic, 3, 3, &bad, 0, 0);
        }
        assert_eq!(pic, before);
        // A picture shorter than its size says is left alone.
        draw_pointer(&mut pic[..8], 3, 3, &p, 0, 0);
    }
}
