//! The Clean theme: Traditional's layout as black glass. Polished slabs floating over pure
//! black, white as the only accent, bright hairline rims, soft corners. No hue, no scene,
//! and no mascot until the person picks one in the Nook. Glass rules: `crate::style::glass`.

use remedy_ui::style::Theme;
use remedy_ui::{El, Ui, Window};

use crate::fs::Fs;
use crate::themes::campfire::kit;
use crate::themes::ThemeInfo;

pub const ID: &str = "clean";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Clean",
        blurb: "Black glass: every control, nothing extra. Floating panes, bright edges, no colour.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage,
    }
}

pub const PALETTE: [(&str, kit::Rgb); 11] = [
    ("bg", 0x000000),
    ("panel", 0x070707),
    ("card", 0x0e0e0e),
    ("text", 0xffffff),
    ("muted", 0xa8a8ad),
    ("accent", 0xffffff),
    ("on_accent", 0x000000),
    ("danger", 0xff6b6b),
    ("warn", 0xf5c451),
    ("ok", 0x5ee38f),
    ("line", 0x1c1c1c),
];

fn tune(t: &mut Theme) {
    crate::themes::campfire::apply_palette(t, &PALETTE, 0xfafafa);
    t.radii.small = 6.0;
    t.radii.medium = 10.0;
    t.radii.large = 16.0;
    t.stroke = 1.0;
    t.colors.custom.insert(crate::style::GLASS.into(), remedy_ui::core::Color::WHITE);
}

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    crate::views::session::screen(ui, fs, win)
}

/// Whether Clean is the theme on screen.
pub(crate) fn on(fs: &Fs) -> bool {
    fs.with(|m| crate::themes::current(m).id == ID)
}

/// [`on`], followed as the theme changes: for parts not rebuilt with the stage (the rail).
pub(crate) fn on_now(fs: &Fs) -> bool {
    fs.revs.settings.get();
    fs.revs.rooms.get();
    fs.revs.screen.get();
    on(fs)
}
