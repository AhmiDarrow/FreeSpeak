//! FreeSpeak's interface on RemedyUI.
//!
//! [`skin`]: a FreeSpeak skin (`.fskin`) as a RemedyUI theme.
//! [`lang`]: the words on screen.
//! [`model`]: FreeSpeak's state and actions, without drawing; the views read it.
//! [`settings`]: the settings screen, on the same settings file as before.
//! [`app`]: the window.

pub mod app;
pub mod back;
pub mod background;
pub mod backdrop;
pub mod emoji;
pub mod fonts;
pub mod fs;
pub mod giphy;
pub mod help;
pub mod home;
pub mod icon;
pub mod instance;
pub mod keys;
pub mod lang;
pub mod logic;
mod local_chat;
pub mod markdown;
pub mod model;
mod nook;
pub mod plugins;
pub mod settings;
pub mod settings_index;
pub mod share;
pub mod skin;
pub mod style;
pub mod tooltips;
pub mod tour;
pub mod sounds;
mod panels;
mod text_workspace;
pub mod stage;
pub mod test_hooks;
pub mod themes;
pub mod viewer;
pub mod views;

/// Hands the Android activity to RemedyUI, so the window opens on it.
#[cfg(target_os = "android")]
pub fn android_attach(app: remedy_ui::android::AndroidApp) {
    remedy_ui::android::attach(app);
}
