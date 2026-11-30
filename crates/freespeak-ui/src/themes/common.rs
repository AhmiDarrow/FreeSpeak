//! What every theme shares: the screen for a space whose required theme this device
//! cannot run, the theme switch every stage carries, and small helpers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use remedy_ui::core::Insets;
use remedy_ui::layout::Align;
use remedy_ui::paint::Image;
use remedy_ui::reactive::Memo;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::themes::{current, Why};

/// The space requires a theme this device cannot show, and its host keeps out members
/// who would see Traditional instead: say why, and offer the way out.
pub fn blocked(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let why = fs.with(|m| match current(m).why {
        Why::Blocked(why) => why,
        _ => String::new(),
    });
    let f = fs.clone();
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Center)
        .padding(Insets::all(unit * 8.0))
        .gap(unit * 3.0)
        .child(w::heading(ui, 2, t("This hub needs its own theme")))
        .child(w::text(ui, why).variant("muted"))
        .child(w::text(ui, t("Its host requires that theme and does not let members in with Traditional. Updating FreeSpeak may bring it.")).variant("muted"))
        .child(w::button(ui, t("Leave this hub"), move || crate::stage::leave(&f)).variant("primary"))
}

/// The theme switch a stage carries: opens Settings → Appearance → Theme. Hidden where
/// the space's host requires its theme.
pub fn theme_button(ui: &Ui, fs: &Fs) -> El {
    let (s, r, f) = (fs.revs.settings, fs.revs.rooms, fs.clone());
    let can = Memo::new(move || {
        s.get();
        r.get();
        f.with(|m| current(m).can_switch)
    });
    let (u, f2) = (ui.clone(), fs.clone());
    show(ui, move || can.get(), move || {
        let f = f2.clone();
        let button = u.el("icon_button").variant("quiet")
            .align(remedy_ui::layout::Align::Center).justify(remedy_ui::layout::Justify::Center)
            .child(w::icon(&u, w::Icon::Image, u.theme().type_scale.body + 3.0))
            .on_click(move || crate::stage::open_theme_picker(&f))
            .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button)
                .label(t("Theme")).action(remedy_ui::a11y::Action::Click));
        w::tooltip(&button, t("Change how FreeSpeak looks and is laid out (Ctrl+Shift+T goes back to Traditional)"));
        button
    })
    .el()
}

/// Settings, as a button for stages that hide the rail's.
pub fn settings_button(ui: &Ui, fs: &Fs) -> El {
    let f = fs.clone();
    w::icon_button(ui, w::Icon::Settings, t("Settings"), move || crate::stage::open_settings(&f)).variant("quiet")
}

/// Leave hub: back to Home, through the model's own leave of the session.
pub fn leave_button(ui: &Ui, fs: &Fs) -> El {
    let f = fs.clone();
    w::icon_button(ui, w::Icon::External, t("Leave hub"), move || crate::stage::leave(&f)).variant("quiet")
}

// ----- Art slots (docs/design/themes.md, "Quality bar and art slots") -----

/// Where an installed FreeSpeak keeps its `assets` folder, for the program at `exe`: beside
/// it (Windows), in the app's `Resources` (macOS), in `share/freespeak` (Linux .deb and
/// AppImage), and where Android unpacked the package's assets (`FREESPEAK_ASSETS`). The
/// installers ship `assets/themes` to these places (`pack/check-theme-assets.py`).
pub fn install_assets_dirs(exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("FREESPEAK_ASSETS").map(std::path::PathBuf::from).into_iter().collect();
    if let Some(dir) = exe.parent() {
        dirs.push(dir.join("assets"));
        dirs.push(dir.join("..").join("Resources").join("assets"));
        dirs.push(dir.join("..").join("share").join("freespeak").join("assets"));
    }
    dirs
}

/// Where finished art for the built-in themes is looked for, in order: the data folder's
/// `themes/<id>/` (a person's own replacement), the install's `assets/themes/<id>/`, then
/// the source tree's (development builds).
fn art_dirs(theme: &str) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    ART_ROOT.with(|r| {
        if let Some(root) = r.borrow().as_ref() {
            dirs.push(root.join(theme));
        }
    });
    if let Ok(exe) = std::env::current_exe() {
        dirs.extend(install_assets_dirs(&exe).into_iter().map(|d| d.join("themes").join(theme)));
    }
    dirs.push(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("themes").join(theme));
    dirs
}

type ThemeSlots<T> = HashMap<String, HashMap<String, T>>;
type SlotCuts = HashMap<Cut, Option<Rc<[Image]>>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Cut {
    Strip(u32),
    Nine(u32),
}

thread_local! {
    static ART_ROOT: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) };
    static ART: RefCell<ThemeSlots<Option<Image>>> = RefCell::new(HashMap::new());
    /// All kits share these slices; repainting clones one Rc and leaves the images in place.
    static CUTS: RefCell<ThemeSlots<SlotCuts>> = RefCell::new(HashMap::new());
}

fn cut(theme: &str, slot: &str, kind: Cut, make: impl FnOnce() -> Option<Vec<Image>>) -> Option<Rc<[Image]>> {
    if let Some(hit) = CUTS.with(|c| c.borrow().get(theme)?.get(slot)?.get(&kind).cloned()) {
        return hit;
    }
    let got = make().map(Rc::from);
    CUTS.with(|c| {
        c.borrow_mut().entry(theme.to_owned()).or_default().entry(slot.to_owned()).or_default().insert(kind, got.clone());
    });
    got
}

/// The data folder's `themes` folder, where a person's own art for a built-in theme goes.
pub fn set_art_root(dir: std::path::PathBuf) {
    ART_ROOT.with(|r| *r.borrow_mut() = Some(dir));
    ART.with(|a| a.borrow_mut().clear());
    CUTS.with(|c| c.borrow_mut().clear());
}

/// Most bytes one art file may have (a 4096 x 4096 picture is well under it).
const ART_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// Largest side of a decoded art picture.
const ART_MAX_SIDE: u32 = 8192;

/// A slot's picture, decoded once and kept (one image, so renderers cache it once).
fn art_image(theme: &str, slot: &str) -> Option<remedy_ui::paint::Image> {
    // Slot names are ours, but keep them plain: no paths out of the folder.
    if slot.is_empty() || !slot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    if let Some(hit) = ART.with(|a| a.borrow().get(theme)?.get(slot).cloned()) {
        return hit;
    }
    let found = art_dirs(theme).into_iter().find_map(|d| {
        let path = d.join(format!("{slot}.png"));
        let len = std::fs::metadata(&path).ok()?.len();
        if len > ART_MAX_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let (w, h, mut rgba) = freespeak_core::avatar::decode_rgba(&bytes).ok()?;
        if w == 0 || h == 0 || w > ART_MAX_SIDE || h > ART_MAX_SIDE {
            return None;
        }
        crate::views::premultiply(&mut rgba);
        Some(remedy_ui::paint::Image::new(w, h, std::sync::Arc::from(rgba)))
    });
    ART.with(|a| a.borrow_mut().entry(theme.to_owned()).or_default().insert(slot.to_owned(), found.clone()));
    found
}

/// The picture for `slot` of `theme`, or `None` so the theme draws its own art.
pub fn art(theme: &str, slot: &str) -> Option<remedy_ui::paint::Image> {
    art_image(theme, slot)
}

fn art_rgba(theme: &str, slot: &str) -> Option<(u32, u32, std::sync::Arc<[u8]>)> {
    art_image(theme, slot).map(|i| (i.width, i.height, i.pixels))
}

/// A sprite sheet of `cell_w` x `cell_h` cells for `slot`, for `remedy_ui::stage::sprite`.
pub fn art_sheet(theme: &str, slot: &str, cell_w: u32, cell_h: u32) -> Option<remedy_ui::stage::SpriteSheet> {
    let img = art(theme, slot)?;
    (cell_w > 0 && cell_h > 0).then(|| remedy_ui::stage::SpriteSheet::new(img, cell_w, cell_h))
}

/// Part of a picture as a picture of its own.
fn crop(w: u32, px: &[u8], x: u32, y: u32, cw: u32, ch: u32) -> remedy_ui::paint::Image {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        out.extend_from_slice(&px[start..start + (cw * 4) as usize]);
    }
    remedy_ui::paint::Image::new(cw, ch, std::sync::Arc::from(out))
}

/// A horizontal strip of `frames` equal frames for `slot`.
pub fn art_strip(theme: &str, slot: &str, frames: u32) -> Option<Rc<[Image]>> {
    cut(theme, slot, Cut::Strip(frames), || {
        let (w, h, px) = art_rgba(theme, slot)?;
        if frames == 0 || w % frames != 0 {
            return None;
        }
        let fw = w / frames;
        Some((0..frames).map(|i| crop(w, &px, i * fw, 0, fw, h)).collect())
    })
}

/// `slot` cut for nine-slice drawing at `inset` pixels from each edge: corners, edges and
/// middle, row by row from the top left.
pub fn art_nine(theme: &str, slot: &str, inset: u32) -> Option<Rc<[Image]>> {
    cut(theme, slot, Cut::Nine(inset), || {
        let (w, h, px) = art_rgba(theme, slot)?;
        if inset == 0 || inset >= w.div_ceil(2) || inset >= h.div_ceil(2) {
            return None;
        }
        let xs = [(0, inset), (inset, w - 2 * inset), (w - inset, inset)];
        let ys = [(0, inset), (inset, h - 2 * inset), (h - inset, inset)];
        let mut parts = Vec::with_capacity(9);
        for (y, ch) in ys {
            for (x, cw) in xs {
                parts.push(crop(w, &px, x, y, cw, ch));
            }
        }
        Some(parts)
    })
}

/// The ask before using a theme a space sends (Settings → Appearance → Themes a space sends:
/// Ask first). FreeSpeak's own card: what the theme is, who made it, how big it is and its
/// hash, so the member decides knowing what runs.
pub fn theme_ask(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let Some(d) = fs.with(|m| m.theme_dl.clone()) else { return w::column(ui) };
    let by = if d.author.is_empty() { String::new() } else { crate::tf!(" by {}", d.author) };
    let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
    w::card(ui)
        .fill_width()
        .padding(Insets::all(unit * 3.0))
        .gap(unit * 2.0)
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("This hub's theme").to_owned()))
        .child(w::heading(ui, 3, crate::tf!("This hub has its own theme: {}{} {}", d.name, by, d.version)))
        .child(w::text(ui, crate::tf!("{}. It runs in a sandbox on this device and cannot change what the safety number, invites or permission prompts say.", crate::logic::file_size(d.size))).variant("muted"))
        .child(w::text(ui, crate::tf!("SHA-256 {}", d.sha)).variant("code").selectable(true))
        .child(
            w::wrap(ui)
                .gap(unit * 2.0)
                .child(w::button(ui, t("Use this theme"), move || f1.act(|m| crate::themes::custom::download::consent(m, false))).variant("primary"))
                .child(w::button(ui, t("Always use themes hubs send"), move || f2.act(|m| crate::themes::custom::download::consent(m, true))).variant("quiet"))
                .child(w::button(ui, t("Not now"), move || f3.act(crate::themes::custom::download::decline)).variant("quiet")),
        )
}

#[cfg(test)]
mod art_tests {
    use super::*;

    /// The installers' layouts (pack/): each puts `assets` where one of these looks.
    #[test]
    fn installed_assets_are_found_in_each_installers_layout() {
        let p = std::path::Path::new;
        let has = |exe: &str, want: &str| install_assets_dirs(p(exe)).iter().any(|d| d.components().eq(p(want).components()));
        assert!(has("C:/Program Files/FreeSpeak/freespeak.exe", "C:/Program Files/FreeSpeak/assets"), "Windows: beside the program");
        assert!(has("/A/FreeSpeak.app/Contents/MacOS/freespeak", "/A/FreeSpeak.app/Contents/MacOS/../Resources/assets"), "macOS");
        assert!(has("/usr/bin/freespeak", "/usr/bin/../share/freespeak/assets"), "Linux .deb and AppImage");
    }

    #[test]
    fn missing_or_odd_slots_are_none() {
        assert!(art("no-such-theme", "background").is_none());
        assert!(art("campfire", "../secret").is_none());
        assert!(art("campfire", "").is_none());
        assert!(art_strip("no-such-theme", "fire", 4).is_none());
        assert!(art_nine("no-such-theme", "panel", 8).is_none());
    }

    #[test]
    fn a_picture_in_the_data_folder_is_found_and_cut() {
        let dir = std::env::temp_dir().join(format!("fs-art-{}", std::process::id()));
        let theme_dir = dir.join("testtheme");
        std::fs::create_dir_all(&theme_dir).unwrap();
        // 6 x 3 picture: a strip of three 2 x 3 frames.
        let png = freespeak_core::avatar::encode_png(&[255u8; 6 * 3 * 4], 6, 3).unwrap();
        std::fs::write(theme_dir.join("strip.png"), png).unwrap();
        set_art_root(dir.clone());
        let img = art("testtheme", "strip").expect("found");
        assert_eq!((img.width, img.height), (6, 3));
        assert_eq!(art_strip("testtheme", "strip", 3).map(|f| f.len()), Some(3));
        assert!(art_strip("testtheme", "strip", 4).is_none(), "frames must divide the width");
        assert!(art_nine("testtheme", "strip", 1).is_some());
        assert!(art_nine("testtheme", "strip", 2).is_none(), "the insets must leave a middle");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cut_pieces_are_shared_and_cleared_with_the_art_root() {
        let art = || Some(vec![Image::new(1, 1, vec![0; 4].into())]);
        set_art_root(std::path::PathBuf::from("art-a"));
        let first = cut("test", "slot", Cut::Strip(1), art).unwrap();
        let cached = cut("test", "slot", Cut::Strip(1), || panic!("cached cut must be reused")).unwrap();
        assert!(Rc::ptr_eq(&first, &cached));

        set_art_root(std::path::PathBuf::from("art-b"));
        let replacement = cut("test", "slot", Cut::Strip(1), art).unwrap();
        assert!(!Rc::ptr_eq(&first, &replacement));
    }
}
