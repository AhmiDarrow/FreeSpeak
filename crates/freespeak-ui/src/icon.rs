//! FreeSpeak's app icon: the pixel chain break in `branding/icon`, the one picture the window,
//! the taskbar, the tray and notifications show. It is pixel art, so every size it was drawn
//! at goes to RemedyUI as drawn, and RemedyUI scales any other size from the next larger
//! drawing by the nearest pixel, never blending.

use std::sync::OnceLock;

use remedy_ui::host::{TrayImage, WindowIcon};

/// The drawn sizes the running app uses (the larger ones are for packages and stores).
const DRAWN: [&[u8]; 7] = [
    include_bytes!("../../../branding/icon/freespeak-icon-16.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-24.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-32.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-48.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-64.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-128.png"),
    include_bytes!("../../../branding/icon/freespeak-icon-256.png"),
];

/// One drawing, premultiplied as RemedyUI takes it.
fn decode(png: &[u8]) -> Option<WindowIcon> {
    let (w, h, rgba) = freespeak_core::avatar::decode_rgba(png).ok()?;
    if w != h {
        return None;
    }
    let premultiplied = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let m = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
            [m(r), m(g), m(b), a]
        })
        .collect();
    WindowIcon::new(w, premultiplied)
}

/// The icon at every drawn size, scaled by the nearest pixel elsewhere (decoded once).
pub fn artwork() -> Option<WindowIcon> {
    static ART: OnceLock<Option<WindowIcon>> = OnceLock::new();
    ART.get_or_init(|| DRAWN.iter().filter_map(|png| decode(png)).reduce(WindowIcon::with_size).map(WindowIcon::pixel_art))
        .clone()
}

/// The icon `size` pixels square, for a notification's picture or a tray icon's fallback.
pub fn image(size: u32) -> Option<TrayImage> {
    let at = artwork()?.scaled(size);
    Some(TrayImage { size: at.size(), rgba: at.rgba().to_vec() })
}

/// The rail's Home mark (the house with the bubble in it), at each size it is drawn at, from
/// the smallest. Pixel art like the icon: shown at a drawn size or a whole multiple of one.
const HOME: [&[u8]; 7] = [
    include_bytes!("../../../branding/icon/freespeak-home-40.png"),
    include_bytes!("../../../branding/icon/freespeak-home-48.png"),
    include_bytes!("../../../branding/icon/freespeak-home-50.png"),
    include_bytes!("../../../branding/icon/freespeak-home-60.png"),
    include_bytes!("../../../branding/icon/freespeak-home-64.png"),
    include_bytes!("../../../branding/icon/freespeak-home-70.png"),
    include_bytes!("../../../branding/icon/freespeak-home-80.png"),
];

/// The Home mark's drawings as pictures for the interface, smallest first (decoded once).
pub fn home_pictures() -> &'static [remedy_ui::paint::Image] {
    static PICS: OnceLock<Vec<remedy_ui::paint::Image>> = OnceLock::new();
    PICS.get_or_init(|| {
        HOME.iter()
            .filter_map(|png| decode(png))
            .map(|at| remedy_ui::paint::Image::new(at.size(), at.size(), std::sync::Arc::from(at.rgba())))
            .collect()
    })
}

/// [`home_pictures`] without their colour, for a theme that has none (Clean).
pub fn home_pictures_grey() -> &'static [remedy_ui::paint::Image] {
    static PICS: OnceLock<Vec<remedy_ui::paint::Image>> = OnceLock::new();
    PICS.get_or_init(|| {
        HOME.iter()
            .filter_map(|png| decode(png))
            .map(|at| {
                let mut px = at.rgba().to_vec();
                for p in px.as_chunks_mut::<4>().0 {
                    // By the brightest channel: the bright lines come out white, the dark stays dark.
                    let v = (u16::from(p[0].max(p[1]).max(p[2])) * 5 / 4).min(u16::from(p[3])) as u8;
                    (p[0], p[1], p[2]) = (v, v, v);
                }
                remedy_ui::paint::Image::new(at.size(), at.size(), std::sync::Arc::from(px))
            })
            .collect()
    })
}

/// The icon as a picture for the interface (the About page), drawn at `size` pixels and
/// shown pixel-sharp with `widgets::pixel_image`.
pub fn picture(size: u32) -> Option<remedy_ui::paint::Image> {
    let at = artwork()?.scaled(size);
    Some(remedy_ui::paint::Image::new(at.size(), at.size(), std::sync::Arc::from(at.rgba())))
}
