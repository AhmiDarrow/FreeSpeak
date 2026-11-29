//! The keys Settings names (push to talk, mute, deafen while FreeSpeak has focus), as
//! RemedyUI key events: the same `Ctrl+Shift+M`, `Space`, `F13` and `` ` `` strings the
//! settings file has always held.

use remedy_ui::input::{Buttons, Key, KeyEvent, Modifiers, PointerEvent, PointerPhase};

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
    Chord::parse(spec).is_some_and(|chord| matches_chord(e, &chord))
}

fn matches_chord(e: &KeyEvent, c: &Chord) -> bool {
    let named = |n: &str| matches!(&e.key, Key::Named(k) if k == n);
    match c.key {
        K::Ctrl => named("Control"),
        K::Shift => named("Shift"),
        K::Alt => named("Alt"),
        K::Mouse4 | K::Mouse5 | K::MouseMiddle => false,
        ref k => remedy_key(k).is_some_and(|key| key == e.key && mods(c) == e.modifiers),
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

/// The input that started a local PTT hold. It must still be released if the
/// configured shortcut, modifier state, or focused element changes.
pub(crate) enum PttHold {
    Keyboard { key: Key, physical: String, modifiers: Modifiers },
    Mouse(Buttons),
}

impl PttHold {
    pub(crate) fn press_key(e: &KeyEvent, spec: &str) -> Option<Self> {
        let chord = Chord::parse(spec)?;
        if !e.pressed || e.repeat || !matches_chord(e, &chord) {
            return None;
        }
        Some(Self::Keyboard { key: e.key.clone(), physical: e.physical.clone(), modifiers: mods(&chord) })
    }

    pub(crate) fn releases_key(&self, e: &KeyEvent) -> bool {
        let Self::Keyboard { key, physical, modifiers } = self else { return false };
        if e.pressed {
            return false;
        }
        let same_key = if physical.is_empty() || e.physical.is_empty() {
            *key == e.key
        } else {
            *physical == e.physical
        };
        same_key || match &e.key {
            Key::Named(name) if name == "Control" => modifiers.ctrl,
            Key::Named(name) if name == "Shift" => modifiers.shift,
            Key::Named(name) if name == "Alt" => modifiers.alt,
            _ => false,
        }
    }

    pub(crate) fn releases_mouse(&self, e: &PointerEvent) -> bool {
        matches!(self, Self::Mouse(button) if !e.buttons.contains(*button) || e.phase == PointerPhase::Cancel)
    }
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

    #[test]
    fn foreground_ptt_releases_the_pressed_key_or_any_required_modifier() {
        let press = KeyEvent::press(Key::Space).with_physical("Space").with_modifiers(Modifiers::CTRL);
        let hold = PttHold::press_key(&press, "Ctrl+Space").expect("matching chord");
        assert!(hold.releases_key(&KeyEvent::release(Key::Space).with_physical("Space")));
        assert!(hold.releases_key(&KeyEvent::release(Key::Named("Control".into())).with_physical("ControlLeft")));
        assert!(!hold.releases_key(&KeyEvent::release(Key::Named("Alt".into()))));
        assert!(!hold.releases_key(&press));
        assert!(PttHold::press_key(&press.with_repeat(true), "Ctrl+Space").is_none());

        let press = KeyEvent::press(Key::Character("m".into())).with_physical("KeyM");
        let hold = PttHold::press_key(&press, "M").expect("matching key");
        let release = KeyEvent::release(Key::Character("M".into())).with_physical("KeyM");
        assert!(hold.releases_key(&release), "physical release works if layout or case changed");
    }

}
