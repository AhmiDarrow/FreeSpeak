//! Rooms inside a space: text chat rooms and voice rooms.

use crate::error::{Error, Result};
use crate::node::NodeKind;

/// Built-in General text room created with a chat-capable space.
pub const GENERAL_TEXT_ROOM_ID: u32 = 1;
/// Built-in General voice room created with a voice-capable space.
pub const GENERAL_VOICE_ROOM_ID: u32 = 2;
/// A RoomJoin with this value leaves the sender's voice node and keeps the hub connection.
pub const NO_VOICE_ROOM_ID: u32 = 0;
pub const DEFAULT_ROOM_NAME: &str = "General";
pub const MAX_ROOM_NAME_BYTES: usize = 64;
pub const MAX_ROOMS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    Text,
    Voice,
}

impl RoomKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RoomKind::Text => "text",
            RoomKind::Voice => "voice",
        }
    }

    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(RoomKind::Text),
            1 => Ok(RoomKind::Voice),
            other => Err(Error::protocol(format!("unknown node kind {other}"))),
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            RoomKind::Text => 0,
            RoomKind::Voice => 1,
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "text" | "chat" => Ok(RoomKind::Text),
            "voice" | "speak" => Ok(RoomKind::Voice),
            other => Err(Error::protocol(format!("unknown node kind {other:?}"))),
        }
    }

    pub fn allowed_on(self, node: NodeKind) -> bool {
        match self {
            RoomKind::Text => node.allows_chat(),
            RoomKind::Voice => node.allows_voice(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRoom {
    pub id: u32,
    pub name: String,
    pub kind: RoomKind,
    /// 0 = unlimited. Enforced for both text and voice rooms.
    pub max_users: u32,
    /// Default rooms created with the space; they cannot be deleted.
    pub builtin: bool,
    /// When true, only roles with View in this room (via a grant or a
    /// space-level permission that is not overridden off) can see it.
    pub private: bool,
    /// When true, members who may view the room can fetch its earlier
    /// messages from the host. Off by default: history is not handed to
    /// new members unless the host chose it for this room.
    pub history: bool,
    /// Slow mode: seconds a member waits between messages here (0: off).
    /// People who may manage messages in the room are not slowed.
    pub slow_secs: u32,
}

/// Longest slow mode a room may have: six hours.
pub const MAX_SLOW_SECS: u32 = 6 * 3600;
/// Seats in a new space's voice room (0 would be no cap).
pub const DEFAULT_VOICE_SEATS: u32 = 25;

impl SpaceRoom {
    pub fn general_text() -> Self {
        Self {
            id: GENERAL_TEXT_ROOM_ID,
            name: DEFAULT_ROOM_NAME.into(),
            kind: RoomKind::Text,
            max_users: 0,
            builtin: true,
            private: false,
            history: true,
            slow_secs: 0,
        }
    }

    pub fn general_voice() -> Self {
        Self {
            id: GENERAL_VOICE_ROOM_ID,
            name: DEFAULT_ROOM_NAME.into(),
            kind: RoomKind::Voice,
            max_users: DEFAULT_VOICE_SEATS,
            builtin: true,
            private: false,
            history: false,
            slow_secs: 0,
        }
    }
}

/// Default rooms for a newly created space of this node type.
pub fn default_rooms(node: NodeKind) -> Vec<SpaceRoom> {
    let mut out = Vec::new();
    if node.allows_chat() {
        out.push(SpaceRoom::general_text());
    }
    if node.allows_voice() {
        out.push(SpaceRoom::general_voice());
    }
    out
}

pub fn normalize_room_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(Error::protocol("node name is empty"));
    }
    if n.len() > MAX_ROOM_NAME_BYTES {
        return Err(Error::protocol("node name must be 1 to 64 bytes"));
    }
    if n.chars().any(|c| c.is_control()) {
        return Err(Error::protocol("node name contains control characters"));
    }
    Ok(n.to_string())
}

/// Live snapshot: catalog plus who is currently in each voice room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomState {
    pub rooms: Vec<SpaceRoom>,
    /// `(leaf, room_id)` for connected members (and the host) in a voice room.
    pub occupancy: Vec<(u32, u32)>,
}

impl RoomState {
    pub fn room(&self, id: u32) -> Option<&SpaceRoom> {
        self.rooms.iter().find(|r| r.id == id)
    }

    pub fn voice_room_of(&self, leaf: u32) -> Option<u32> {
        self.occupancy
            .iter()
            .find(|(l, id)| *l == leaf && self.room(*id).is_some_and(|r| r.kind == RoomKind::Voice))
            .map(|(_, r)| *r)
    }

    /// The others in `leaf`'s voice room (text rooms are not counted).
    pub fn voice_peers_of(&self, leaf: u32) -> std::collections::BTreeSet<u32> {
        let is_voice = |id: u32| self.room(id).is_some_and(|r| r.kind == RoomKind::Voice);
        let Some(mine) = self.occupancy.iter().find(|(l, r)| *l == leaf && is_voice(*r)).map(|(_, r)| *r) else {
            return Default::default();
        };
        self.occupancy.iter().filter(|(l, r)| *r == mine && *l != leaf).map(|(l, _)| *l).collect()
    }

    pub fn members_in(&self, room_id: u32) -> Vec<u32> {
        self.occupancy
            .iter()
            .filter(|(_, r)| *r == room_id)
            .map(|(l, _)| *l)
            .collect()
    }

    pub fn count_in(&self, room_id: u32) -> usize {
        self.occupancy.iter().filter(|(_, r)| *r == room_id).count()
    }

    pub fn first_text(&self) -> Option<u32> {
        self.rooms
            .iter()
            .find(|r| r.kind == RoomKind::Text)
            .map(|r| r.id)
    }

    pub fn first_voice(&self) -> Option<u32> {
        self.rooms
            .iter()
            .find(|r| r.kind == RoomKind::Voice)
            .map(|r| r.id)
    }

    pub fn default_text_id() -> u32 {
        GENERAL_TEXT_ROOM_ID
    }

    /// Where `leaf` sits: its voice room and its text room.
    pub fn seats_of(&self, leaf: u32) -> Seat {
        let mut seat = Seat { leaf, voice: None, text: None };
        for (l, r) in &self.occupancy {
            if *l == leaf {
                match self.room(*r).map(|x| x.kind) {
                    Some(RoomKind::Voice) => seat.voice = Some(*r),
                    Some(RoomKind::Text) => seat.text = Some(*r),
                    None => {}
                }
            }
        }
        seat
    }

    /// Who moved between `self` and `next`, or `None` when the rooms
    /// themselves changed (then the whole state is sent).
    pub fn seat_changes(&self, next: &RoomState) -> Option<Vec<Seat>> {
        if self.rooms != next.rooms {
            return None;
        }
        let seats = |s: &RoomState| {
            let mut m: std::collections::HashMap<u32, Seat> = std::collections::HashMap::new();
            for (l, r) in &s.occupancy {
                let e = m.entry(*l).or_insert(Seat { leaf: *l, voice: None, text: None });
                match s.room(*r).map(|x| x.kind) {
                    Some(RoomKind::Voice) => e.voice = Some(*r),
                    Some(RoomKind::Text) => e.text = Some(*r),
                    None => {}
                }
            }
            m
        };
        let (old, new) = (seats(self), seats(next));
        let mut out: Vec<Seat> = new.values().filter(|s| old.get(&s.leaf) != Some(*s)).copied().collect();
        out.extend(old.keys().filter(|l| !new.contains_key(l)).map(|&leaf| Seat { leaf, voice: None, text: None }));
        out.sort_by_key(|s| s.leaf);
        (out.len() <= MAX_SEAT_CHANGES).then_some(out)
    }

    /// Apply seat changes the host sent.
    pub fn apply_seats(&mut self, seats: &[Seat]) {
        let moved: std::collections::HashSet<u32> = seats.iter().map(|s| s.leaf).collect();
        self.occupancy.retain(|(l, _)| !moved.contains(l));
        for s in seats {
            for r in [s.voice, s.text].into_iter().flatten() {
                if self.room(r).is_some() {
                    self.occupancy.push((s.leaf, r));
                }
            }
        }
    }
}

/// Where one member sits now (`None`: not in a room of that kind). Sent
/// instead of the whole [`RoomState`] when only people moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub leaf: u32,
    pub voice: Option<u32>,
    pub text: Option<u32>,
}

/// Most seat changes in one message; more is sent as the whole state.
pub const MAX_SEAT_CHANGES: usize = 4096;

pub fn encode_seats(seats: &[Seat]) -> Vec<u8> {
    let mut p = Vec::with_capacity(4 + seats.len() * 12);
    p.extend_from_slice(&(seats.len() as u32).to_be_bytes());
    for s in seats {
        p.extend_from_slice(&s.leaf.to_be_bytes());
        // 0 is never a room id.
        p.extend_from_slice(&s.voice.unwrap_or(0).to_be_bytes());
        p.extend_from_slice(&s.text.unwrap_or(0).to_be_bytes());
    }
    p
}

pub fn decode_seats(data: &[u8]) -> Result<Vec<Seat>> {
    let n_raw = data.get(0..4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).ok_or_else(|| Error::protocol("truncated seats"))?;
    let n = crate::protocol::cap_count(n_raw, data.len() - 4, 12, MAX_SEAT_CHANGES)?;
    let word = |i: usize| u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
    Ok((0..n)
        .map(|k| {
            let at = 4 + k * 12;
            let opt = |v: u32| (v != 0).then_some(v);
            Seat { leaf: word(at), voice: opt(word(at + 4)), text: opt(word(at + 8)) }
        })
        .collect())
}

/// A request to change the room catalog. The host applies it (after
/// permission checks) and broadcasts a [`RoomState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomOp {
    Create {
        name: String,
        kind: RoomKind,
        max_users: u32,
    },
    Rename {
        id: u32,
        name: String,
    },
    Delete {
        id: u32,
    },
    Reorder {
        ids: Vec<u32>,
    },
    SetLimit {
        id: u32,
        max_users: u32,
    },
    SetPrivate {
        id: u32,
        private: bool,
    },
    /// Whether members may fetch this room's earlier messages.
    SetHistory {
        id: u32,
        on: bool,
    },
    /// Slow mode for a room (0: off).
    SetSlowMode {
        id: u32,
        secs: u32,
    },
}

/// Apply an operation to a catalog. Does not check member permissions.
pub fn apply_op(rooms: &mut Vec<SpaceRoom>, node: NodeKind, op: &RoomOp) -> Result<u32> {
    apply_op_after(rooms, node, op, 0)
}

/// Apply an operation, allocating new IDs above the host's saved high-water mark.
pub fn apply_op_after(
    rooms: &mut Vec<SpaceRoom>,
    node: NodeKind,
    op: &RoomOp,
    last_assigned_id: u32,
) -> Result<u32> {
    match op {
        RoomOp::Create {
            name,
            kind,
            max_users,
        } => {
            if rooms.len() >= MAX_ROOMS {
                return Err(Error::protocol(
                    "this hub already has the maximum number of nodes",
                ));
            }
            if !kind.allowed_on(node) {
                return Err(Error::protocol(format!(
                    "this host does not support {} nodes",
                    kind.as_str()
                )));
            }
            let name = normalize_room_name(name)?;
            let id = rooms
                .iter()
                .map(|r| r.id)
                .max()
                .unwrap_or(0)
                .max(last_assigned_id)
                .checked_add(1)
                .ok_or_else(|| Error::protocol("this hub has no unused node IDs"))?
                .max(3);
            rooms.push(SpaceRoom {
                id,
                name,
                kind: *kind,
                max_users: *max_users,
                builtin: false,
                private: false,
                // Whoever can open a text node sees what is in it, older things too (Host settings changes it).
                history: *kind == RoomKind::Text,
                slow_secs: 0,
            });
            Ok(id)
        }
        RoomOp::Rename { id, name } => {
            let name = normalize_room_name(name)?;
            let r = rooms
                .iter_mut()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            r.name = name;
            Ok(*id)
        }
        RoomOp::Delete { id } => {
            let r = rooms
                .iter()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            if r.builtin {
                return Err(Error::protocol("the default node cannot be deleted"));
            }
            rooms.retain(|r| r.id != *id);
            Ok(*id)
        }
        RoomOp::Reorder { ids } => {
            if ids.len() != rooms.len() {
                return Err(Error::protocol("node order must list every node"));
            }
            // Built on a copy: a bad list must leave the rooms as they were.
            let mut left = rooms.clone();
            let mut next = Vec::with_capacity(left.len());
            for id in ids {
                let Some(pos) = left.iter().position(|r| r.id == *id) else {
                    return Err(Error::protocol("node order includes an unknown node"));
                };
                next.push(left.remove(pos));
            }
            if !left.is_empty() {
                return Err(Error::protocol("node order is missing a node"));
            }
            *rooms = next;
            Ok(0)
        }
        RoomOp::SetLimit { id, max_users } => {
            let r = rooms
                .iter_mut()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            r.max_users = *max_users;
            Ok(*id)
        }
        RoomOp::SetPrivate { id, private } => {
            let r = rooms
                .iter_mut()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            r.private = *private;
            Ok(*id)
        }
        RoomOp::SetHistory { id, on } => {
            let r = rooms
                .iter_mut()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            r.history = *on;
            Ok(*id)
        }
        RoomOp::SetSlowMode { id, secs } => {
            if *secs > MAX_SLOW_SECS {
                return Err(Error::protocol("slow mode is at most six hours"));
            }
            let r = rooms
                .iter_mut()
                .find(|r| r.id == *id)
                .ok_or_else(|| Error::protocol("unknown node"))?;
            r.slow_secs = *secs;
            Ok(*id)
        }
    }
}

/// Guarantee the built-in rooms for this node type exist.
pub fn ensure_default_rooms(rooms: &mut Vec<SpaceRoom>, node: NodeKind) {
    if rooms.is_empty() {
        *rooms = default_rooms(node);
        return;
    }
    if node.allows_chat() && !rooms.iter().any(|r| r.kind == RoomKind::Text) {
        rooms.insert(0, SpaceRoom::general_text());
    }
    if node.allows_voice() && !rooms.iter().any(|r| r.kind == RoomKind::Voice) {
        let idx = rooms
            .iter()
            .position(|r| r.kind == RoomKind::Text)
            .map(|i| i + 1)
            .unwrap_or(0);
        rooms.insert(idx, SpaceRoom::general_voice());
    }
    for r in rooms.iter_mut() {
        if r.id == GENERAL_TEXT_ROOM_ID && r.kind == RoomKind::Text {
            r.builtin = true;
        }
        if r.id == GENERAL_VOICE_ROOM_ID && r.kind == RoomKind::Voice {
            r.builtin = true;
        }
    }
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    #[test]
    fn moves_travel_as_seats_and_land_the_same() {
        let rooms = default_rooms(NodeKind::Combined);
        let (text, voice) = (rooms[0].id, rooms[1].id);
        assert!(text != 0 && voice != 0, "0 means no node on the wire");
        let old = RoomState { rooms: rooms.clone(), occupancy: vec![(0, voice), (0, text), (5, voice), (6, text)] };
        let next = RoomState { rooms, occupancy: vec![(0, voice), (0, text), (6, voice), (7, text)] };
        let seats = old.seat_changes(&next).unwrap();
        assert_eq!(seats.len(), 3, "5 left, 6 moved, 7 came: {seats:?}");
        let wire = decode_seats(&encode_seats(&seats)).unwrap();
        assert_eq!(wire, seats);
        let mut applied = old.clone();
        applied.apply_seats(&wire);
        for leaf in [0, 5, 6, 7] {
            assert_eq!(applied.seats_of(leaf), next.seats_of(leaf));
        }
        let mut renamed = next.clone();
        renamed.rooms[0].name = "lobby".into();
        assert_eq!(next.seat_changes(&renamed), None, "a node changed: the whole state");
        assert!(decode_seats(&[0, 0, 0, 2, 0]).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_node() {
        let c = default_rooms(NodeKind::Chat);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, RoomKind::Text);
        assert!(c[0].builtin);
        let s = default_rooms(NodeKind::Speak);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].kind, RoomKind::Voice);
        let both = default_rooms(NodeKind::Combined);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].kind, RoomKind::Text);
        assert_eq!(both[1].kind, RoomKind::Voice);
        let g = default_rooms(NodeKind::Game);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].kind, RoomKind::Text);
    }

    #[test]
    fn cannot_delete_builtin_or_create_wrong_kind() {
        let mut rooms = default_rooms(NodeKind::Combined);
        assert!(apply_op(
            &mut rooms,
            NodeKind::Combined,
            &RoomOp::Delete {
                id: GENERAL_TEXT_ROOM_ID
            }
        )
        .is_err());
        assert!(apply_op(
            &mut rooms,
            NodeKind::Chat,
            &RoomOp::Create {
                name: "Talk".into(),
                kind: RoomKind::Voice,
                max_users: 0,
            }
        )
        .is_err());
        let id = apply_op(
            &mut rooms,
            NodeKind::Combined,
            &RoomOp::Create {
                name: " Lounge ".into(),
                kind: RoomKind::Text,
                max_users: 0,
            },
        )
        .unwrap();
        assert!(id >= 3);
        assert_eq!(rooms.last().unwrap().name, "Lounge");
        apply_op(&mut rooms, NodeKind::Combined, &RoomOp::Delete { id }).unwrap();
        assert_eq!(rooms.len(), 2);
    }
}
