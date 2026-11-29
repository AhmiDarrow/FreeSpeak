//! A tooltip for everything that can be pressed, typed in or moved, in every theme.
//!
//! RemedyUI's automatic tooltips show, for whatever is under the pointer without a tooltip
//! of its own, what this module says: a plain explanation for the controls whose names do not
//! explain themselves (PTT, VAD, Open mic and the like), else its accessible description,
//! else its name. Themes draw the same controls in their own way but name them the same, so
//! one table covers them all.

use remedy_ui::El;
use remedy_ui::widgets as w;

use crate::lang::t;

/// The explanation for a control named `name` (in the language in use), if it needs one.
pub fn explain(name: &str) -> Option<&'static str> {
    let name = name.trim();
    let is = |english: &'static str| name == t(english) || name == english;
    let said = if is("PTT") {
        t("Push to talk: your microphone sends only while you hold your talk key")
    } else if is("VAD") {
        t("Voice activated: your microphone sends when it hears you speak")
    } else if is("Open mic") {
        t("Open mic: your microphone sends all the time it is on")
    } else if is("Talk by") {
        t("How your microphone decides when to send")
    } else if is("Mic on") || is("Mic off") || is("Mute mic") {
        t("Turn your microphone on or off")
    } else if is("Deafen") {
        t("Stop hearing everyone. Your microphone is not changed.")
    } else if is("Share screen") {
        t("Show your screen or a window to people in this hub")
    } else if is("Volumes") {
        t("Set how loud each person is for you")
    } else if is("Attach") {
        t("Send a file")
    } else if is("GIFs") {
        t("Find a GIF to send")
    } else if is("Send") {
        t("Send your message (Enter)")
    } else if is("Theme") {
        t("Change how FreeSpeak looks")
    } else if is("Invite") {
        t("Make an invite so someone can join this hub")
    } else if is("Leave hub") {
        t("Leave this hub and go home")
    } else if is("All messages") {
        t("Show the whole chat")
    } else if is("End-to-end encrypted") {
        t("Messages and voice here are encrypted end to end: only the people in this hub can read or hear them")
    } else if name.starts_with(t("Safety number")) {
        t("Compare this number with the others in the hub: if it matches, no one is listening in")
    } else if is("Hide ring") {
        t("Hide the voice ring")
    } else if is("Hold to talk") {
        t("Hold to send your voice while in push to talk")
    } else {
        return None;
    };
    Some(said)
}

/// What the tooltip says for `el`, or `None` for an element that is not something to use.
pub fn text(el: &El) -> Option<String> {
    let said = w::auto_tooltip_text(el)?;
    // A description already explains; a bare name may need it.
    let name = el.info().and_then(|i| i.semantics).and_then(|s| s.name().map(str::to_owned));
    match name.as_deref().and_then(explain) {
        Some(more) if said == name.as_deref().unwrap_or_default().trim() => Some(more.to_owned()),
        _ => Some(said),
    }
}

/// Turns tooltips on for everything in the window.
pub fn enable(ui: &remedy_ui::Ui) {
    w::auto_tooltips(ui, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_that_do_not_explain_themselves_are_explained() {
        for name in ["PTT", "VAD", "Open mic", "Mic on", "Mic off", "Deafen", "Share screen", "Volumes", "Attach", "GIFs", "Send", "Theme", "Invite", "Leave hub", "All messages", "End-to-end encrypted", "Safety number E1BD60…97DF"] {
            assert!(explain(name).is_some_and(|s| s.len() > name.len()), "{name} gets an explanation");
        }
        assert_eq!(explain("Maple Wren"), None, "a person's name is its own tooltip");
    }
}
