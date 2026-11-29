//! Host node types: chat, speak, combined, or game.

use crate::error::{Error, Result};

/// What a private node will carry. Admission is the same for all three;
/// the host simply refuses the channels a type does not allow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeKind {
    /// Encrypted text only. Voice frames are dropped.
    Chat,
    /// Encrypted voice only. Application (chat) frames are rejected.
    Speak,
    /// Both text and voice. Default for new hosts.
    #[default]
    Combined,
    /// Persistent game files (mods, maps, configs) plus chat for coordination.
    Game,
}

impl NodeKind {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "chat" => Ok(NodeKind::Chat),
            "speak" => Ok(NodeKind::Speak),
            "combined" | "combo" | "both" => Ok(NodeKind::Combined),
            "game" => Ok(NodeKind::Game),
            other => Err(Error::protocol(format!(
                "unknown host type {other:?}; use chat, speak, combined, or game"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            NodeKind::Chat => "chat",
            NodeKind::Speak => "speak",
            NodeKind::Combined => "combined",
            NodeKind::Game => "game",
        }
    }

    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(NodeKind::Chat),
            1 => Ok(NodeKind::Speak),
            2 => Ok(NodeKind::Combined),
            3 => Ok(NodeKind::Game),
            other => Err(Error::protocol(format!("unknown host type byte {other}"))),
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            NodeKind::Chat => 0,
            NodeKind::Speak => 1,
            NodeKind::Combined => 2,
            NodeKind::Game => 3,
        }
    }

    pub fn allows_chat(self) -> bool {
        !matches!(self, NodeKind::Speak)
    }

    pub fn allows_voice(self) -> bool {
        !matches!(self, NodeKind::Chat | NodeKind::Game)
    }

    pub fn allows_game_files(self) -> bool {
        matches!(self, NodeKind::Game)
    }
}

impl std::fmt::Display for NodeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn load_node_kind(path: &std::path::Path) -> Result<Option<NodeKind>> {
    if !path.exists() {
        return Ok(None);
    }
    let s = std::fs::read_to_string(path)?;
    Ok(Some(NodeKind::parse(s.trim())?))
}

pub fn save_node_kind(path: &std::path::Path, kind: NodeKind) -> Result<()> {
    crate::storage::atomic_write(path, format!("{}\n", kind.as_str()).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_permissions() {
        assert_eq!(NodeKind::parse("CHAT").unwrap(), NodeKind::Chat);
        assert_eq!(NodeKind::parse("speak").unwrap(), NodeKind::Speak);
        assert_eq!(NodeKind::parse("combined").unwrap(), NodeKind::Combined);
        assert!(NodeKind::Chat.allows_chat() && !NodeKind::Chat.allows_voice());
        assert!(!NodeKind::Speak.allows_chat() && NodeKind::Speak.allows_voice());
        assert!(NodeKind::Combined.allows_chat() && NodeKind::Combined.allows_voice());
        assert_eq!(NodeKind::parse("game").unwrap(), NodeKind::Game);
        assert!(NodeKind::Game.allows_chat() && !NodeKind::Game.allows_voice());
        assert!(NodeKind::Game.allows_game_files());
        assert!(!NodeKind::Chat.allows_game_files());
        assert_eq!(NodeKind::from_u8(3).unwrap().as_u8(), 3);
        assert_eq!(NodeKind::from_u8(2).unwrap().as_u8(), 2);
    }
}
