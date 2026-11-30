//! The screens and their parts, each built once and kept up to date by the model's signals.

pub mod about;
pub mod appearance;
pub mod backup;
pub mod chat;
pub mod find;
pub mod first_run;
pub mod gifs;
pub mod glyphs;
pub mod help;
pub mod host;
pub mod home;
pub mod home_board;
pub mod navigation;
pub(crate) mod hub_icon;
pub mod pair;
pub mod path_prompt;
pub mod picker;
pub mod plugins;
pub mod rail;
pub mod rich;
pub mod safety_intro;
pub mod session;
pub mod share;
pub mod voice;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use freespeak_core::avatar;
use freespeak_core::paths::DataDir;
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Justify};
use remedy_ui::paint::Image;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::Screen;

/// A dialog's content keeps its width where the window allows and shrinks with a narrower
/// one (a phone's width) instead of running past its edge.
pub fn narrow_dialog(l: &mut remedy_ui::layout::LayoutStyle) {
    l.max_width = remedy_ui::layout::Length::Percent(1.0);
    l.min_width = remedy_ui::layout::Length::Px(0.0);
}

/// The connecting screen: what is happening, and that it stays on your machine.
pub fn connecting(ui: &Ui, fs: &Fs) -> El {
    let label = fs.with(|m| match &m.screen {
        Screen::Connecting { label } => label.clone(),
        _ => String::new(),
    });
    let unit = ui.theme().spacing.unit;
    let f1 = fs.clone();
    let cancel = w::button(ui, t("Cancel"), move || f1.act(crate::model::Model::leave_session)).variant("quiet");
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Center)
        .justify(Justify::Start)
        .padding(crate::views::ins(unit * 30.0, unit * 4.0, unit * 4.0, unit * 4.0))
        .gap(unit * 2.0)
        .child(w::heading(ui, 2, label))
        .child(w::text(ui, t("This stays on your machine.")).variant("muted"))
        .child(w::spinner(ui, t("Connecting…")))
        .child(cancel)
}

thread_local! {
    /// Avatar pictures by fingerprint and the avatar revision they were read at.
    static AVATARS: RefCell<HashMap<String, (u64, Image)>> = RefCell::new(HashMap::new());
}

/// The avatar of the member with fingerprint `fp`: their own picture when this device has
/// it, else the one drawn from their key.
pub fn avatar_image(data_dir: &Path, fp: &str, rev: u64) -> Option<Image> {
    if let Some(img) = AVATARS.with(|a| a.borrow().get(fp).filter(|(r, _)| *r == rev).map(|(_, i)| i.clone())) {
        return Some(img);
    }
    let dir = DataDir::new(data_dir.to_path_buf());
    let cached = dir.avatar_file(fp);
    let png = cached.is_file().then(|| std::fs::read(&cached).ok()).flatten();
    let (w, h, mut rgba) = match png {
        Some(png) => avatar::decode_rgba(&png).ok()?,
        None => (avatar::AVATAR_PX, avatar::AVATAR_PX, avatar::default_rgba(fp)),
    };
    premultiply(&mut rgba);
    let img = Image::new(w, h, Arc::from(rgba));
    AVATARS.with(|a| {
        let mut a = a.borrow_mut();
        if a.len() > 2048 {
            a.clear();
        }
        a.insert(fp.to_owned(), (rev, img.clone()));
    });
    Some(img)
}

/// Straight alpha to premultiplied, in place.
pub fn premultiply(rgba: &mut [u8]) {
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        if a == 255 {
            continue;
        }
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
}

/// An avatar `size` square for `fp`, rounded, named `name` for screen readers.
pub fn avatar(ui: &Ui, fs: &Fs, fp: &str, name: &str, size: f32) -> El {
    let (dir, rev) = fs.with(|m| (m.data_dir.clone(), m.avatar_rev));
    match avatar_image(&dir, fp, rev) {
        Some(img) => w::image(ui, img, name.to_owned())
            .width(size)
            .height(size)
            .layout(|l| l.shrink = 0.0)
            .variant("avatar"),
        None => w::avatar(ui, name, size, ui.theme().colors.accent),
    }
}

/// A small caption over a group ("FRIENDS", "VOICE").
pub fn caption(ui: &Ui, text: &str) -> El {
    w::text(ui, text.to_uppercase()).variant("caption")
}

/// Initials for a rail tile: two letters from the first words.
pub fn initials(name: &str) -> String {
    crate::logic::initials(name)
}

/// Insets from the top, end, bottom and start, in that order.
pub fn ins(top: f32, end: f32, bottom: f32, start: f32) -> Insets {
    Insets { top, end, bottom, start }
}
