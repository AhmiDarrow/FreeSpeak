//! FreeSpeak's own line icons, drawn the way RemedyUI draws its icons (a 24-unit grid,
//! round 2-unit strokes in the element's foreground color): the settings sliders and the
//! question mark; and the Home mark, a pixel-art picture.

use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::{CornerRadii, Point, Rect};
use remedy_ui::paint::{Brush, Item, Path, PathEl, Sampling, Stroke, StrokeCap, StrokeJoin};
use remedy_ui::{El, PaintCx, Ui};

/// Which icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Sliders,
    Help,
    Paw,
    /// The line through an icon for what is off.
    Slash,
}

fn path(g: Glyph) -> Path {
    let mut p = Path::new();
    let pt = Point::new;
    match g {
        Glyph::Sliders => {
            for (row, knob) in [(6.0, 16.0), (12.0, 8.0), (18.0, 13.0)] {
                p.move_to(pt(3.0, row));
                p.line_to(pt(knob - 2.6, row));
                p.move_to(pt(knob + 2.6, row));
                p.line_to(pt(21.0, row));
                append(&mut p, &Path::circle(pt(knob, row), 2.6));
            }
        }
        Glyph::Slash => {
            p.move_to(pt(4.0, 4.0));
            p.line_to(pt(20.0, 20.0));
        }
        Glyph::Paw => {
            for (x, y) in [(5.0, 11.0), (9.5, 6.0), (14.5, 6.0), (19.0, 11.0)] {
                append(&mut p, &Path::circle(pt(x, y), 1.7));
            }
            p.move_to(pt(12.0, 11.5));
            p.cubic_to(pt(15.0, 11.5), pt(17.5, 15.5), pt(16.8, 18.0));
            p.cubic_to(pt(16.0, 20.6), pt(13.5, 19.2), pt(12.0, 19.2));
            p.cubic_to(pt(10.5, 19.2), pt(8.0, 20.6), pt(7.2, 18.0));
            p.cubic_to(pt(6.5, 15.5), pt(9.0, 11.5), pt(12.0, 11.5));
            p.close();
        }
        Glyph::Help => {
            append(&mut p, &Path::circle(pt(12.0, 12.0), 9.5));
            p.move_to(pt(9.2, 9.4));
            p.cubic_to(pt(9.4, 6.4), pt(14.8, 6.2), pt(14.8, 9.4));
            p.cubic_to(pt(14.8, 11.6), pt(12.0, 11.8), pt(12.0, 14.0));
            p.move_to(pt(12.0, 17.2));
            p.line_to(pt(12.0, 17.3));
        }
    }
    p
}

/// Adds `src`'s elements to `dst`.
fn append(dst: &mut Path, src: &Path) {
    map(dst, src, |q| q);
}

/// Adds `src`'s elements to `dst`, each point moved by `t`.
fn map(dst: &mut Path, src: &Path, t: impl Fn(Point) -> Point) {
    for el in src.elements() {
        match *el {
            PathEl::MoveTo(a) => {
                dst.move_to(t(a));
            }
            PathEl::LineTo(a) => {
                dst.line_to(t(a));
            }
            PathEl::QuadTo(a, b) => {
                dst.quad_to(t(a), t(b));
            }
            PathEl::CubicTo(a, b, c) => {
                dst.cubic_to(t(a), t(b), t(c));
            }
            PathEl::Close => {
                dst.close();
            }
        }
    }
}

/// Draws `g` filling the painter's element.
pub fn draw(g: Glyph, cx: &mut PaintCx<'_>) {
    let k = cx.size.width.min(cx.size.height) / 24.0;
    let (ox, oy) = ((cx.size.width - 24.0 * k) / 2.0, (cx.size.height - 24.0 * k) / 2.0);
    let mut path = Path::new();
    map(&mut path, &self::path(g), |q| Point::new(ox + q.x * k, oy + q.y * k));
    let stroke = Stroke { width: (2.0 * k).max(1.0), cap: StrokeCap::Round, join: StrokeJoin::Round, dashes: Vec::new() };
    cx.list.push(Item::StrokePath { path, stroke, brush: Brush::Solid(cx.style.foreground) });
}

/// An icon element `size` square, decorative (its parent names it).
pub fn glyph(ui: &Ui, g: Glyph, size: f32) -> El {
    ui.el("icon")
        .width(size)
        .height(size)
        .layout(|l| l.shrink = 0.0)
        .paint(move |cx| draw(g, cx))
        .semantics(Semantics::new(Role::Image).hidden(true))
}

/// `el` with a line through its middle while `off()`: an icon that is off says so by its
/// shape, not by colour alone.
pub fn struck(el: El, size: f32, off: impl Fn() -> bool + 'static) -> El {
    let ui = el.ui().clone();
    let line = ui.el("struck").row().align(remedy_ui::layout::Align::Center).justify(remedy_ui::layout::Justify::Center)
        .pass_through()
        .layout(|l| {
            l.position = remedy_ui::layout::Position::Absolute;
            l.inset = remedy_ui::core::Insets::all(0.0);
        })
        .child(glyph(&ui, Glyph::Slash, size));
    el.layout(|l| if l.position != remedy_ui::layout::Position::Absolute { l.position = remedy_ui::layout::Position::Relative })
        .child(crate::settings::hide_when(line, move || !off()))
}

/// The Home mark, `size` square: FreeSpeak's pixel-art house with the app icon's bubble inside
/// (`branding/icon/freespeak-home-<size>.png`). Decorative (its parent names it).
pub fn home_mark(ui: &Ui, size: f32) -> El {
    ui.el("home_mark")
        .width(size)
        .height(size)
        .layout(|l| l.shrink = 0.0)
        .paint(|cx| {
            let grey = cx.theme.colors.custom.contains_key(crate::style::GLASS);
            let pics = if grey { crate::icon::home_pictures_grey() } else { crate::icon::home_pictures() };
            let sizes: Vec<u32> = pics.iter().map(|p| p.width).collect();
            let Some((i, times)) = home_fit(cx.size.width.min(cx.size.height) * cx.scale, &sizes) else { return };
            let Some(pic) = pics.get(i) else { return };
            // Whole device pixels: the drawing (or a whole multiple of it), centred.
            let side = (pic.width * times) as f32 / cx.scale;
            let snap = |v: f32| (v * cx.scale).round() / cx.scale;
            let x = snap(cx.pixel_box.min.x + (cx.pixel_box.width() - side) / 2.0);
            let y = snap(cx.pixel_box.min.y + (cx.pixel_box.height() - side) / 2.0);
            cx.list.push(Item::Image {
                image: pic.clone(),
                rect: Rect::new(x, y, x + side, y + side),
                radii: CornerRadii::ZERO,
                sampling: Sampling::Nearest,
            });
        })
        .semantics(Semantics::new(Role::Image).hidden(true))
}

/// Which drawing of the Home mark to show in `device` pixels, and how many times over: the
/// largest whole multiple of a drawn size that fits, so every drawn pixel stays square and
/// sharp; the smallest drawing when none fits (scaled down). `None` with no drawings.
pub fn home_fit(device: f32, sizes: &[u32]) -> Option<(usize, u32)> {
    let best = sizes
        .iter()
        .enumerate()
        .flat_map(|(i, &s)| (1..=8u32).map(move |k| (i, k, s * k)))
        .filter(|&(_, _, px)| px as f32 <= device + 0.01)
        .max_by_key(|&(_, k, px)| (px, std::cmp::Reverse(k)));
    match best {
        Some((i, k, _)) => Some((i, k)),
        None => sizes.iter().enumerate().min_by_key(|(_, s)| **s).map(|(i, _)| (i, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [u32; 7] = [40, 48, 50, 60, 64, 70, 80];

    #[test]
    fn the_home_mark_shows_a_drawn_size_or_a_whole_multiple() {
        let px = |d: f32| home_fit(d, &SIZES).map(|(i, k)| SIZES[i] * k);
        // The rail's 40 px mark on common screen scales.
        assert_eq!(px(40.0), Some(40));
        assert_eq!(px(50.0), Some(50));
        assert_eq!(px(60.0), Some(60));
        assert_eq!(px(70.0), Some(70));
        assert_eq!(px(80.0), Some(80));
        assert_eq!(px(100.0), Some(100), "50 twice over at 250%");
        assert_eq!(px(120.0), Some(120), "60 twice over at 300%");
        assert_eq!(px(45.0), Some(40), "never larger than the space");
        assert_eq!(home_fit(30.0, &SIZES), Some((0, 1)), "the smallest when none fits");
        assert_eq!(home_fit(40.0, &[]), None);
        // Prefers the drawing over a repeat of a smaller one.
        assert_eq!(home_fit(80.0, &SIZES), Some((6, 1)));
    }

    #[test]
    fn every_home_drawing_is_embedded_and_square() {
        let pics = crate::icon::home_pictures();
        assert_eq!(pics.iter().map(|p| p.width).collect::<Vec<_>>(), SIZES);
        assert!(pics.iter().all(|p| p.width == p.height));
    }
}
