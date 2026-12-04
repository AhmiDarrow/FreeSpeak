//! The back button and gesture (Android's, and the Back key some mice and keyboards have):
//! it closes what is on top, one step at a time — Settings or the guide, the rooms drawer,
//! a dialog over Home, the share form, then the session (back to Home, or on a phone that
//! stays connected FreeSpeak is put away with the hub kept); in the first run it
//! goes to the step before, as its Back button does. On Home nothing takes it, so the
//! window leaves as the platform's back does. Escape closes Settings, the guide, Find and a
//! plugin's panel the same way, and nothing more (it never leaves a hub).

use remedy_ui::input::Key;
use remedy_ui::El;

use crate::fs::{Fs, Overlay};
use crate::model::{HomeModal, Model, Screen};

/// Makes `root` answer the back key for FreeSpeak, and Escape for an open overlay.
pub fn attach(fs: &Fs, root: &El) {
    let fs = fs.clone();
    let _ = root.clone().on_key(move |e| {
        e.pressed
            && match e.key {
                Key::Back => step(&fs),
                Key::Escape => close_overlay(&fs),
                _ => false,
            }
    });
}

/// Closes Settings, the guide, Find or a plugin's panel; Settings is saved first, as its
/// Done button does. False when none is open.
pub fn close_overlay(fs: &Fs) -> bool {
    let open = fs.overlay.get_untracked().unwrap_or(Overlay::None);
    if open == Overlay::None {
        return false;
    }
    if open == Overlay::Settings {
        fs.act(|m| {
            m.persist();
            m.apply_settings_to_session();
        });
    }
    fs.overlay.set(Overlay::None);
    true
}

/// Takes one step back; false when there is nothing left to close.
pub fn step(fs: &Fs) -> bool {
    if close_overlay(fs) {
        return true;
    }
    if fs.rooms_open.get_untracked().unwrap_or(false) {
        fs.rooms_open.set(false);
        return true;
    }
    if fs.with(|m| m.home_modal != HomeModal::None) {
        fs.act(|m| m.home_modal = HomeModal::None);
        return true;
    }
    if crate::views::first_run::step_back(fs) {
        return true;
    }
    // The share form is closed before the hub is left.
    if fs.with(|m| matches!(&m.screen, Screen::Session(s) if s.share.dialog.is_some())) {
        fs.act(|m| {
            if let Screen::Session(s) = &mut m.screen {
                s.share.close_panel();
            }
        });
        return true;
    }
    // Leaving a hub by mistake would silently end its messages: there it is a button's job.
    if fs.with(|m| matches!(m.screen, Screen::Session(_)) && m.settings.stay_connected) && crate::background::put_away() {
        return true;
    }
    if fs.with(|m| matches!(m.screen, Screen::Session(_) | Screen::Connecting { .. })) {
        fs.act(Model::leave_session);
        return true;
    }
    false
}
