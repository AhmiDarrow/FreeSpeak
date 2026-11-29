//! The keys Settings names (push to talk, mute, deafen while FreeSpeak has focus), as
//! RemedyUI key events: the same `Ctrl+Shift+M`, `Space`, `F13` and `` ` `` strings the
//! settings file has always held.

use remedy_ui::input::{Buttons, Key, KeyEvent, Modifiers};

use crate::background::{Chord, Key as K};

/// The RemedyUI key for a key name the settings accept (modifiers and mouse buttons are
/// not keys of their own here).
pub fn remedy_key(k: &K) -> Option<Key> {
    Some(match k {
        K::Char(c) => Key::Character(c.to_ascii_lowercase().to_string()),
        K::Digit(d) => Key::Character(d.to_string()),
        K::F(n) => Key::F(*n),
        K::Space => Key::Space,
        K::Tab => Key::Tab,
        K::Grave => Key::Character("`".into()),
        K::Insert => Key::Named("Insert".into()),
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::CapsLock => Key::Named("CapsLock".into()),
        K::Pause => Key::Named("Pause".into()),
        K::ScrollLock => Key::Named("ScrollLock".into()),
        _ => return None,
    })
}

/// True when `e` is the key of the chord `spec` names, with exactly its modifiers. A
/// modifier on its own (`Ctrl` for push to talk) matches that modifier's key.
pub fn matches(e: &KeyEvent, spec: &str) -> bool {
    let Some(c) = Chord::parse(spec) else { return false };
    let named = |n: &str| matches!(&e.key, Key::Named(k) if k == n);
    match c.key {
        K::Ctrl => named("Control"),
        K::Shift => named("Shift"),
        K::Alt => named("Alt"),
        K::Mouse4 | K::Mouse5 | K::MouseMiddle => false,
        ref k => remedy_key(k).is_some_and(|key| key == e.key && mods(&c) == e.modifiers),
    }
}

/// The mouse button a keybind names (`Mouse3`/middle, `Mouse4`/back, `Mouse5`/forward).
pub fn mouse_button(spec: &str) -> Option<Buttons> {
    match Chord::parse(spec)?.key {
        K::MouseMiddle => Some(Buttons::MIDDLE),
        K::Mouse4 => Some(Buttons::BACK),
        K::Mouse5 => Some(Buttons::FORWARD),
        _ => None,
    }
}

fn mods(c: &Chord) -> Modifiers {
    Modifiers { ctrl: c.ctrl, shift: c.shift, alt: c.alt, meta: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keybinds_read_like_settings_write_them() {
        let space = KeyEvent::press(Key::Space);
        assert!(matches(&space, "Space"));
        assert!(!matches(&space, "Ctrl+Space"));
        assert!(!matches(&space, ""));
        assert!(!matches(&space, "not a key"));
        let ctrl_m = KeyEvent::press(Key::Character("m".into())).with_modifiers(Modifiers::CTRL);
        assert!(matches(&ctrl_m, "Ctrl+M"));
        assert!(!matches(&ctrl_m, "M"));
        assert!(remedy_key(&K::Char('M')).is_some());
        assert!(remedy_key(&K::F(13)).is_some());
        assert_eq!(mouse_button("Mouse4"), Some(Buttons::BACK));
        assert_eq!(mouse_button("M"), None);
    }
}
