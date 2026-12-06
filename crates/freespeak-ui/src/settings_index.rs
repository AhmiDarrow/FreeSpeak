//! What Settings search looks through: every part of every tab, by title, with the words
//! of the choices in it. `the_index_names_every_part` keeps it in step with the tabs.

use crate::logic::SettingsTab;

/// One part: its tab, its title, whether it shows only in Advanced, and words inside it.
pub struct Part {
    pub tab: SettingsTab,
    pub title: &'static str,
    pub advanced: bool,
    pub words: &'static [&'static str],
}

/// Every part, in tab order.
pub const PARTS: &[Part] = &[
    Part { tab: SettingsTab::General, title: "Language", advanced: false, words: &[] },
    Part { tab: SettingsTab::General, title: "Data directory", advanced: true, words: &["This folder never leaves this device on its own."] },
    Part { tab: SettingsTab::General, title: "Name", advanced: false, words: &["Or type your own"] },
    Part { tab: SettingsTab::General, title: "Backup", advanced: false, words: &[] },
    Part { tab: SettingsTab::General, title: "Keybinds", advanced: false, words: &["Push to talk", "Mute", "Deafen"] },
    Part { tab: SettingsTab::General, title: "Background and gaming", advanced: true, words: &["Closing the window keeps FreeSpeak running in the tray", "Start minimized to the tray", "Global hotkeys (work while a game or another app has focus)", "Push to talk (hold)", "Mute", "Deafen", "Click a shortcut, press your keys or a side mouse button, then choose Save."] },
    Part { tab: SettingsTab::General, title: "Diagnostic log", advanced: true, words: &["Write a diagnostic log file"] },
    Part { tab: SettingsTab::Voice, title: "Devices", advanced: false, words: &["Microphone", "Speaker"] },
    Part { tab: SettingsTab::Voice, title: "Voice delay", advanced: false, words: &[] },
    Part { tab: SettingsTab::Voice, title: "Voice mode", advanced: false, words: &[] },
    Part { tab: SettingsTab::Voice, title: "Sound", advanced: false, words: &["Reduce background noise (RNNoise)", "Cancel speaker-to-mic echo (AEC3)"] },
    Part { tab: SettingsTab::Voice, title: "Poor connection details", advanced: true, words: &["Bitrate (kbit/s)", "FEC strength", "Jitter buffer (ms)"] },
    Part { tab: SettingsTab::Voice, title: "Voice transport", advanced: true, words: &[] },
    Part { tab: SettingsTab::Chat, title: "Chat", advanced: false, words: &["Show timestamps", "Compact message list", "Enter starts a new line", "Ctrl+Enter", "Command+Enter", "Show pictures in the chat", "Play animated GIFs", "Reduce motion (hold animations on the first frame)", "Format messages", "Message text size"] },
    Part { tab: SettingsTab::Chat, title: "Notifications", advanced: false, words: &["Notify on a new message", "While FreeSpeak is in the background."] },
    Part { tab: SettingsTab::Chat, title: "History", advanced: true, words: &["Keep chat history on this device (days, 0 = keep all)", "Chat lines kept in memory per conversation"] },
    Part { tab: SettingsTab::Chat, title: "Sounds", advanced: false, words: &["Play sounds"] },
    Part { tab: SettingsTab::Chat, title: "Personal melodies", advanced: false, words: &["Note", "Chime", "Rest", "Mention", "Voice"] },
    Part { tab: SettingsTab::Chat, title: "Files other people send", advanced: true, words: &[] },
    Part { tab: SettingsTab::Chat, title: "Scanner details", advanced: true, words: &["Scanner path (optional)", "When a file is flagged"] },
    Part { tab: SettingsTab::Chat, title: "Signature updates (network contact)", advanced: true, words: &["Database mirror (optional)", "HTTP proxy (optional)"] },
    Part { tab: SettingsTab::Chat, title: "Attachment scanning", advanced: true, words: &["Scan inbound attachments with ClamAV"] },
    Part { tab: SettingsTab::Chat, title: "Privacy", advanced: false, words: &["Enable online GIF search with GIPHY (off by default)", "GIF search proxy (optional)"] },
    Part { tab: SettingsTab::Chat, title: "Link previews", advanced: false, words: &["HTTP proxy for opt-in network features"] },
    Part { tab: SettingsTab::Graphics, title: "Drawing the window", advanced: true, words: &["Unlimited"] },
    Part { tab: SettingsTab::Graphics, title: "Smoothness", advanced: true, words: &["Vertical sync", "Vertical sync changes the next time FreeSpeak starts.", "Frame rate limit", "Graphics help"] },
    Part { tab: SettingsTab::Graphics, title: "Screen sharing", advanced: true, words: &["Hardware video decoding", "Processor (slower, works everywhere)", "Decodes with", "Encodes with", "Bitrate (Mbit/s)"] },
    Part { tab: SettingsTab::Host, title: "Roles and permissions", advanced: false, words: &[] },
    Part { tab: SettingsTab::Host, title: "Node override", advanced: false, words: &[] },
    Part { tab: SettingsTab::Host, title: "Welcome to this hub", advanced: false, words: &["Welcome note", "Starting text node", "Starting voice node"] },
    Part { tab: SettingsTab::Host, title: "Bots in this hub", advanced: false, words: &["Recent bot actions (this device)"] },
    Part { tab: SettingsTab::Host, title: "Bots", advanced: false, words: &[] },
    Part { tab: SettingsTab::Host, title: "Scopes for the next invite", advanced: false, words: &[] },
    Part { tab: SettingsTab::Host, title: "Banned and muted", advanced: false, words: &[] },
    Part { tab: SettingsTab::Host, title: "Invite defaults", advanced: false, words: &["TTL (days)"] },
    Part { tab: SettingsTab::Host, title: "Invites, limits, retention", advanced: true, words: &["Max uses (0 = no new cap on existing invites)", "Max members (0 = unlimited)", "Most people connected at once", "Chat retention (days, 0 = keep all)", "Members can issue invites"] },
    Part { tab: SettingsTab::Host, title: "Voice bitrate", advanced: true, words: &[] },
    Part { tab: SettingsTab::Host, title: "Screen sharing in this hub", advanced: true, words: &["Allow screen sharing", "Highest share bitrate (Mbit/s)"] },
    Part { tab: SettingsTab::Host, title: "Online", advanced: true, words: &["Allow members to use online GIF search", "Allow sender-fetched link previews"] },
    Part { tab: SettingsTab::Host, title: "Game files", advanced: true, words: &["Game file area (mods, maps, configs)", "Members can publish game files", "Attachment scanning policy", "Optional", "Off", "Requested"] },
    Part { tab: SettingsTab::Host, title: "Log connections", advanced: true, words: &["Advertise address (optional)"] },
    Part { tab: SettingsTab::Host, title: "The Host Space folder", advanced: true, words: &[] },
    Part { tab: SettingsTab::Host, title: "Theme of this hub", advanced: false, words: &["Theme", "For members", "Let members whose device cannot show it join with Traditional", "Send the latest version of my theme"] },
    Part { tab: SettingsTab::Host, title: "Node colours", advanced: false, words: &["Ocean", "Forest", "Plum", "Amber"] },
    Part { tab: SettingsTab::Host, title: "Node backgrounds and sounds", advanced: false, words: &["Node background", "Node sound theme", "Tidepool", "Observatory", "Workshop"] },
    Part { tab: SettingsTab::Host, title: "Host type", advanced: false, words: &["Listen address", "Largest attachment", "0 means no limit.", "Files kept for people who were away"] },
    Part { tab: SettingsTab::Host, title: "Nodes", advanced: false, words: &["Members can create nodes", "Members can rename and delete nodes", "Host settings for this hub", "Host settings"] },
    Part { tab: SettingsTab::Host, title: "Reaching this hub", advanced: false, words: &[] },
    Part { tab: SettingsTab::Appearance, title: "Theme", advanced: false, words: &[] },
    Part { tab: SettingsTab::Appearance, title: "Colors", advanced: false, words: &["Skin", "Use the theme's own colors"] },
    Part { tab: SettingsTab::Appearance, title: "Animated backgrounds", advanced: false, words: &["Backdrop", "Backdrop quality", "Aurora", "Flames", "Nebula", "Silk", "Clouds"] },
    Part { tab: SettingsTab::Appearance, title: "Interface size", advanced: false, words: &["Stronger contrast", "Reduce motion (hold animations on the first frame)", "Lightweight graphics"] },
    Part { tab: SettingsTab::Appearance, title: "Panel layout", advanced: false, words: &["Navigation rail on the right", "Node sidebar on the right", "Screen sharing panel on the left", "Docked chat width", "Stacked chat height", "Workspaces", "Save current layout"] },
    Part { tab: SettingsTab::Appearance, title: "Fonts", advanced: false, words: &[] },
    Part { tab: SettingsTab::Appearance, title: "The ring", advanced: false, words: &["Show the ring of people while I am in a voice node"] },
    Part { tab: SettingsTab::Appearance, title: "Editor / preview", advanced: false, words: &[] },
    Part { tab: SettingsTab::Plugins, title: "Your plugins", advanced: false, words: &["Lua", "See the code", "Remove"] },
    Part { tab: SettingsTab::Plugins, title: "Add a plugin", advanced: false, words: &["Add a plugin…", "A plugin is one .lua file. You see what it asks for before it is added."] },
    Part { tab: SettingsTab::About, title: "Crypto safety (read-only)", advanced: false, words: &["These cannot be changed. A weaker choice would be a downgrade."] },
    Part { tab: SettingsTab::About, title: "Updates", advanced: false, words: &["Check for updates automatically", "Hide Advanced", "Advanced"] },
];

/// The parts whose title or words hold `query` (any case, in English or in the interface's
/// language), best first: a title match before a match in the words.
pub fn find(query: &str) -> Vec<&'static Part> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let has = |s: &'static str| s.to_lowercase().contains(&q) || crate::lang::t(s).to_lowercase().contains(&q);
    let titled = |p: &Part| has(p.title) || has(p.tab.label_en());
    let first = PARTS.iter().filter(|p| titled(p));
    let then = PARTS.iter().filter(|p| !titled(p) && p.words.iter().any(|w| has(w)));
    first.chain(then).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every titled part in the tabs' source, so a new part cannot be left out of search.
    #[test]
    fn the_index_names_every_part() {
        let sources = [
            include_str!("settings.rs"),
            include_str!("views/host.rs"),
            include_str!("views/appearance.rs"),
            include_str!("views/about.rs"),
        ];
        for src in sources {
            for (i, _) in src.match_indices("section(") {
                let rest = &src[i..];
                let Some(open) = rest.find("t(\"") else { continue };
                if open > 16 {
                    continue;
                }
                let title = &rest[open + 3..];
                let title = &title[..title.find('"').unwrap_or(0)];
                assert!(PARTS.iter().any(|p| p.title == title), "search knows the part {title:?}");
            }
        }
    }

    #[test]
    fn search_finds_advanced_parts_by_a_word_inside_them() {
        let hits = find("bitrate");
        assert!(hits.iter().any(|p| p.title == "Poor connection details" && p.advanced), "{:?}", hits.iter().map(|p| p.title).collect::<Vec<_>>());
        let hits = find("keybinds");
        assert_eq!(hits.first().map(|p| p.title), Some("Keybinds"), "a title match first");
        assert!(find("   ").is_empty());
    }
}
