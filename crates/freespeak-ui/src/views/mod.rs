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
pub(crate) mod node_notifications;
pub(crate) mod node_shortcuts;
pub(crate) mod hub_icon;
pub(crate) mod node_style;
mod node_media;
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
mod workspaces;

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

#[derive(Clone, Copy)]
pub(crate) enum Sidebar {
    Navigation,
    Nodes,
}

impl Sidebar {
    fn side(self, s: &mut freespeak_core::settings::Settings) -> &mut bool {
        match self {
            Self::Navigation => &mut s.navigation_right,
            Self::Nodes => &mut s.nodes_right,
        }
    }

    fn on_right(self, fs: &Fs) -> remedy_ui::reactive::Memo<bool> {
        let (f, rev) = (fs.clone(), fs.revs.settings);
        remedy_ui::reactive::Memo::new(move || {
            rev.get();
            f.with(|m| match self {
                Self::Navigation => m.settings.navigation_right,
                Self::Nodes => m.settings.nodes_right,
            })
        })
    }

    pub(crate) fn collapsed(self, fs: &Fs) -> remedy_ui::reactive::Memo<bool> {
        let (fs, rev) = (fs.clone(), fs.revs.settings);
        remedy_ui::reactive::Memo::new(move || {
            rev.get();
            if matches!(self, Self::Navigation) && Self::rail_folds(&fs) {
                return !fs.rail_open.get();
            }
            fs.with(|m| match self {
                Self::Navigation => m.settings.navigation_collapsed,
                Self::Nodes => m.settings.nodes_collapsed,
            })
        })
    }

    /// In a hub on a phone Clean's rail starts folded; opening it there is for now, and does
    /// not change the rail of a wide window.
    fn rail_folds(fs: &Fs) -> bool {
        fs.width.get() < 720.0 && crate::themes::clean::on_now(fs) && fs.with(|m| matches!(m.screen, Screen::Session(_)))
    }

    pub(crate) fn toggle_rail(fs: &Fs) {
        if remedy_ui::reactive::untrack(|| Self::rail_folds(fs)) {
            fs.rail_open.update(|o| *o = !*o);
        } else {
            fs.act(|m| m.change_settings(|s| s.navigation_collapsed = !s.navigation_collapsed));
        }
    }

    pub(crate) fn at_end(self, fs: &Fs) -> remedy_ui::reactive::Memo<bool> {
        let right = self.on_right(fs);
        remedy_ui::reactive::Memo::new(move || right.get() != crate::lang::is_rtl())
    }

    /// Place the first child at the chosen edge, keeping existing elements and focus.
    pub(crate) fn layout(self, fs: &Fs, row: El) -> El {
        let target = row.clone();
        let at_end = self.at_end(fs);
        row.bind(move || { let _ = target.clone().layout(|l| l.reverse = at_end.get()); })
    }

    /// The menu entry that moves it to the window's other side.
    pub(crate) fn move_item(self, fs: &Fs) -> w::MenuItem {
        let right = fs.with(|m| *self.side(&mut m.settings.clone()));
        let label = match (self, right) {
            (Self::Navigation, true) => t("Move navigation rail left"),
            (Self::Navigation, false) => t("Move navigation rail right"),
            (Self::Nodes, true) => t("Move node sidebar left"),
            (Self::Nodes, false) => t("Move node sidebar right"),
        };
        let f = fs.clone();
        w::MenuItem::new(label, move || f.act_on(0, |m| m.change_settings(|s| {
            let side = self.side(s);
            *side = !*side;
        }))).icon(if right { w::Icon::ArrowLeft } else { w::Icon::ArrowRight })
    }
}

/// A button that is only an icon: `label` is its name, `tip` what it says on hover
/// (RemedyUI's own icon button can only show its name).
pub(crate) fn icon_key(
    ui: &Ui,
    icon: w::Icon,
    label: impl Fn() -> String + 'static,
    tip: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> El {
    use remedy_ui::a11y::{Action, Role, Semantics};
    let b = ui.el("icon_button").align(Align::Center).justify(Justify::Center)
        .child(w::icon(ui, icon, ui.theme().type_scale.body + 3.0))
        .on_click(on_press)
        .semantics(move || Semantics::new(Role::Button).label(label()).action(Action::Click));
    w::tooltip(&b, tip);
    b
}

/// [`icon_key`] with two faces: `second` while `other()`, else `first`; its name is its tooltip.
pub(crate) fn icon_switch(
    ui: &Ui,
    first: w::Icon,
    second: w::Icon,
    other: impl Fn() -> bool + Copy + 'static,
    label: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> El {
    use remedy_ui::a11y::{Action, Role, Semantics};
    let icon = |i| w::icon(ui, i, ui.theme().type_scale.body + 3.0);
    let b = ui.el("icon_button").variant("quiet").align(Align::Center).justify(Justify::Center)
        .child(crate::settings::hide_when(icon(first), other))
        .child(crate::settings::hide_when(icon(second), move || !other()))
        .on_click(on_press)
        .semantics(move || Semantics::new(Role::Button).label(label()).action(Action::Click));
    w::tooltip(&b, label);
    b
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
