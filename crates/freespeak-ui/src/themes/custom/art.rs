//! A theme's art: pictures, pixel art written as text and sprite sheets, decoded once per
//! package and drawn by RemedyUI's stage widgets. Fonts are added to the window once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use freespeak_core::theme_pkg::{self, Package};
use remedy_ui::core::Color;
use remedy_ui::paint::Image;
use remedy_ui::stage as st;
use remedy_ui::style::ColorRole;
use remedy_ui::view::{IntoProp, Prop};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

/// One package's decoded art.
#[derive(Default)]
pub struct Art {
    pkg: Option<Arc<Package>>,
    images: RefCell<HashMap<String, Option<Image>>>,
    sources: RefCell<HashMap<String, Option<st::SpriteSource>>>,
}

impl std::fmt::Debug for Art {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Art").field("theme", &self.pkg.as_ref().map(|p| &p.manifest.id)).finish_non_exhaustive()
    }
}

/// A colour named in pixel art: a theme role, `clear`, or `#rrggbb[aa]`.
pub fn ink(name: &str) -> st::Ink {
    let role = match name {
        "bg" => ColorRole::Bg,
        "panel" => ColorRole::Panel,
        "text" => ColorRole::Text,
        "muted" => ColorRole::Muted,
        "accent" => ColorRole::Accent,
        "ok" => ColorRole::Ok,
        "warn" => ColorRole::Warn,
        "alarm" => ColorRole::Danger,
        "border" => ColorRole::Line,
        "accent_text" => ColorRole::OnAccent,
        "clear" => return st::Ink::Clear,
        other => {
            return match freespeak_core::skins::Color::parse(other) {
                Ok(c) => st::Ink::Color(Color::rgba8(c.r, c.g, c.b, c.a)),
                Err(_) => st::Ink::Clear,
            }
        }
    };
    st::Ink::Role(role)
}

impl Art {
    pub fn new(pkg: Arc<Package>) -> Art {
        Art { pkg: Some(pkg), images: RefCell::default(), sources: RefCell::default() }
    }

    /// The picture at `path`, decoded (the package checked its size before).
    pub fn image(&self, path: &str) -> Option<Image> {
        if let Some(i) = self.images.borrow().get(path) {
            return i.clone();
        }
        let bytes = self.pkg.as_ref()?.file(path)?;
        // shortcut: SVG art is accepted in packages but shown by its description until
        // FreeSpeak's build carries RemedyUI's SVG renderer (resvg is not vendored yet).
        let img = if path.ends_with(".svg") {
            None
        } else {
            remedy_ui::image::decode_for_box(bytes, None, false).ok().map(|d| d.image)
        };
        self.images.borrow_mut().insert(path.to_owned(), img.clone());
        img
    }

    /// Pixel art or a sprite sheet at `path`.
    pub fn source(&self, path: &str) -> Option<st::SpriteSource> {
        if let Some(s) = self.sources.borrow().get(path) {
            return s.clone();
        }
        let made = if path.ends_with(".pixel") {
            self.pkg.as_ref()?.text(path).and_then(|t| theme_pkg::parse_pixel(path, t).ok()).map(|p| {
                let mut art = st::PixelArt::new(p.palette.iter().map(|(c, i)| (*c, ink(i))));
                for (name, fps, frames) in &p.states {
                    let rows: Vec<Vec<&str>> = frames.iter().map(|f| f.iter().map(String::as_str).collect()).collect();
                    let refs: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
                    art = art.animation(name.clone(), &refs, *fps);
                }
                st::SpriteSource::from(art)
            })
        } else if path.ends_with(".sheet") {
            self.pkg.as_ref()?.text(path).and_then(|t| theme_pkg::parse_sheet(path, t).ok()).and_then(|s| {
                let img = self.image(&s.image)?;
                let mut sheet = st::SpriteSheet::new(img, s.cell.0, s.cell.1);
                for (name, cells, fps) in s.states {
                    sheet = sheet.state(name, cells, fps);
                }
                Some(st::SpriteSource::from(sheet))
            })
        } else {
            None
        };
        self.sources.borrow_mut().insert(path.to_owned(), made.clone());
        made
    }

    /// A picture with its description, or the description alone when it cannot be shown.
    pub fn picture(&self, ui: &Ui, path: &str, alt: &str) -> El {
        match self.image(path) {
            Some(img) => {
                let el = ui.el("image").image(img);
                if alt.is_empty() {
                    el
                } else {
                    el.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Image).label(alt.to_owned()))
                }
            }
            None => w::text(ui, alt.to_owned()).variant("muted"),
        }
    }

    /// A sprite from pixel art or a sheet; a plain picture for other art.
    pub fn sprite(&self, ui: &Ui, path: &str, label: Prop<String>, state: Prop<String>, scale: Option<u32>) -> El {
        match self.source(path) {
            Some(src) => {
                let scale = scale.map_or(st::PixelScale::Fixed(4), st::PixelScale::Fixed);
                st::sprite(ui, label, src, state, st::SpriteOptions::default().scale(scale))
            }
            None => {
                let alt = match &label {
                    Prop::Value(s) => s.clone(),
                    Prop::Dynamic(f) => f(),
                };
                self.picture(ui, path, &alt)
            }
        }
    }

    /// Any art fitted to a `size` box: sprites scale to fit, pictures are sized.
    pub fn art_any(&self, ui: &Ui, path: &str, label: Prop<String>, state: Prop<String>, size: f32) -> El {
        match self.source(path) {
            Some(src) => st::sprite(ui, label, src, state, st::SpriteOptions::default().scale(st::PixelScale::Fit)).width(size).height(size),
            None => self.picture(ui, path, "").width(size).height(size),
        }
    }

    /// Adds the theme's fonts to the window (once per window and package).
    pub fn add_fonts(&self, ui: &Ui) {
        thread_local! {
            static DONE: RefCell<std::collections::HashSet<String>> = RefCell::default();
        }
        let Some(pkg) = &self.pkg else { return };
        let key = format!("{:p}:{}", Arc::as_ptr(pkg), pkg.sha_hex());
        if DONE.with(|d| !d.borrow_mut().insert(key)) {
            return;
        }
        let fonts: Vec<String> = pkg.paths().filter(|p| p.starts_with("fonts/")).map(str::to_owned).collect();
        for p in fonts {
            if let Some(b) = pkg.file(&p) {
                // A face goes to the whole window, and stays: one named like a font the window
                // already has would redraw FreeSpeak's own text (safety numbers, the link
                // warning) in the theme's letters. Only new family names are taken.
                let Ok(names) = remedy_ui::text::FontCollection::new().add_owned(b.to_vec()) else { continue };
                let known = ui.update_fonts(|f| f.families());
                if font_names_free(&names, &known) {
                    let _ = ui.add_font(b.to_vec());
                }
            }
        }
    }
}

/// True when none of a theme font's family names is one the window already draws with.
fn font_names_free(names: &[String], known: &[String]) -> bool {
    !names.iter().any(|n| known.iter().any(|k| k.eq_ignore_ascii_case(n.trim())))
}

/// `Prop<String>` from a fixed string, for callers that do not keep one.
pub fn fixed(s: &str) -> Prop<String> {
    s.to_owned().into_prop()
}

#[cfg(test)]
mod font_tests {
    #[test]
    fn a_theme_font_cannot_take_a_name_the_window_draws_with() {
        let known = ["Segoe UI".to_owned(), "Remedy Sans UI".to_owned()];
        assert!(!super::font_names_free(&["segoe ui".into()], &known));
        assert!(!super::font_names_free(&["Lantern Script".into(), "Remedy Sans UI".into()], &known));
        assert!(super::font_names_free(&["Lantern Script".into()], &known));
    }
}
