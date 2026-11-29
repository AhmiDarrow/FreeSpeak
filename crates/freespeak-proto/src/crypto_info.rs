//! Crypto safety invariants. These are not settings: they cannot be changed
//! because a weaker choice would be a downgrade. They are shown in Settings
//! as read-only, with a short explanation.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CryptoInvariant {
    pub name: &'static str,
    pub value: &'static str,
    pub explanation: &'static str,
}

pub const CRYPTO_INVARIANTS: &[CryptoInvariant] = &[
    CryptoInvariant {
        name: "Connection to the host",
        value: "HPKE (X25519, HKDF-SHA256, ChaCha20-Poly1305) to the host's signed key, then ChaCha20-Poly1305 with a separate key each way",
        explanation: "Only the host named in the invite can open the connection. Nobody on the network can read, change, drop, repeat or reorder what passes over it.",
    },
    CryptoInvariant {
        name: "Voice and screen share keys",
        value: "Random per speaker and per share, sealed with HPKE (X25519, HKDF-SHA256, ChaCha20-Poly1305) to each person in the voice node; media sealed with AES-128-GCM",
        explanation: "Only the people in a voice node hold its keys: not members in other nodes, and not the host unless it sits in the node. A new key is made whenever someone leaves. Each member's device key is pinned the first time it is seen, so the host cannot pose as a member to collect keys.",
    },
    CryptoInvariant {
        name: "File transfer keys",
        value: "Random AES-128-GCM key per transfer, in a manifest sealed to the room's readers",
        explanation: "The file's name, type, hash and key travel sealed under the room key, like a message. The host sees only the transfer id, the size, the number of pieces and whether it is a picture, and passes on pieces it cannot read. Game packs and themes are published to the whole hub and stay readable by the host.",
    },
    CryptoInvariant {
        name: "Chat keys",
        value: "One random key per room and generation, sealed with HPKE (X25519, HKDF-SHA256, ChaCha20-Poly1305) to each reader; messages sealed with ChaCha20-Poly1305 and signed with Ed25519",
        explanation: "Only the room's readers hold its key. A new key is made when a reader leaves, and newcomers to a room without history cannot read what came before. Every message is signed by its author's pinned device key, so nobody can forge, change or move one.",
    },
    CryptoInvariant {
        name: "Wire version and magic",
        value: "FSK1 frames, FSCH application payloads",
        explanation: "The on-the-wire framing is part of the protocol. A different magic would not interoperate with this space.",
    },
    CryptoInvariant {
        name: "What the host can read",
        value: "Who talks to whom and when, names, avatars, game packs and themes; chat and files only in rooms it reads",
        explanation: "Chat and files are sealed end to end to a room's readers. A hub run from the desktop app reads every room, and every member is shown that; a headless server reads none unless a room is opened to one of its bots. The host still sees each message's author, room, size, time and the members it mentions, and can drop or delay messages. Names and avatars are signed, so it cannot change them.",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invariants_are_documented() {
        assert!(CRYPTO_INVARIANTS.len() >= 5);
        for inv in CRYPTO_INVARIANTS {
            assert!(!inv.name.is_empty());
            assert!(!inv.value.is_empty());
            assert!(inv.explanation.len() > 20);
        }
        let blob: String = CRYPTO_INVARIANTS.iter().map(|i| format!("{} {} {}", i.name, i.value, i.explanation)).collect();
        assert!(blob.contains("HPKE"));
        assert!(blob.contains("host can read"));
        // Protocol 2 has no MLS: nothing here may claim it.
        assert!(!blob.contains("MLS"), "{blob}");
    }
}
