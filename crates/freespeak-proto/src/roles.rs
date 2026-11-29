//! Space and room roles, permission bits, and moderation operations.
//!
//! The host is authoritative. Clients may hide unauthorized UI, but every
//! mutation is re-checked on the host. Built-in role ids are stable; custom
//! roles start at [`CUSTOM_ROLE_START`].

use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};

pub const ROLE_OWNER: u32 = 1;
pub const ROLE_ADMIN: u32 = 2;
pub const ROLE_MODERATOR: u32 = 3;
pub const ROLE_MEMBER: u32 = 4;
pub const ROLE_GUEST: u32 = 5;
pub const CUSTOM_ROLE_START: u32 = 100;
pub const MAX_CUSTOM_ROLES: usize = 32;
pub const MAX_ROLE_NAME_BYTES: usize = 32;

pub const PERM_VIEW: u32 = 1 << 0;
pub const PERM_JOIN: u32 = 1 << 1;
pub const PERM_SPEAK: u32 = 1 << 2;
pub const PERM_SEND: u32 = 1 << 3;
pub const PERM_ATTACH: u32 = 1 << 4;
pub const PERM_MANAGE_ROOMS: u32 = 1 << 5;
pub const PERM_KICK: u32 = 1 << 6;
pub const PERM_BAN: u32 = 1 << 7;
pub const PERM_MUTE: u32 = 1 << 8;
pub const PERM_MANAGE_ROLES: u32 = 1 << 9;
pub const PERM_MANAGE_BOTS: u32 = 1 << 10;
pub const PERM_MOVE: u32 = 1 << 11;
pub const PERM_CREATE_ROOMS: u32 = 1 << 12;
pub const PERM_INVITE: u32 = 1 << 13;
/// Delete other people's messages. (Anyone may delete their own.)
pub const PERM_MANAGE_MESSAGES: u32 = 1 << 14;
/// Give people a role (one at or below the giver's own rank). Editing what
/// roles may do, adding and deleting them, and room overrides stay with
/// `PERM_MANAGE_ROLES`.
pub const PERM_ASSIGN_ROLES: u32 = 1 << 15;
/// Change Home: pages, sections, blocks and their settings.
pub const PERM_EDIT_HOME: u32 = 1 << 16;
/// Add, change and remove Home posts and events, without the layout.
pub const PERM_POST_HOME: u32 = 1 << 17;
/// Add or change custom (script) widgets, which run on every member's device.
pub const PERM_ADD_WIDGETS: u32 = 1 << 18;
/// Write and change host bots' Lua scripts, which run on the host's
/// computer. Separate from Manage bots, which covers recipes and rules.
pub const PERM_WRITE_BOT_SCRIPTS: u32 = 1 << 19;
/// Ping everyone at once (@everyone, @here), which sounds on every device.
pub const PERM_MENTION_EVERYONE: u32 = 1 << 20;
pub const PERM_ALL: u32 = (1 << 21) - 1;
/// Every bit there was before Mention everyone (perm_version 6).
pub const PERM_ALL_V6: u32 = (1 << 20) - 1;
/// Every bit there was before Write bot scripts (perm_version 5).
pub const PERM_ALL_V5: u32 = (1 << 19) - 1;
/// Every bit there was before Home (perm_version 4).
pub const PERM_ALL_V4: u32 = (1 << 16) - 1;
/// Every bit there was in the first 0.3.0 settings files (perm_version 3).
pub const PERM_ALL_V3: u32 = (1 << 15) - 1;
/// Every bit that existed before 0.3.0. A role saved with all of these was
/// given everything there was, and is given the newer bits on load too.
pub const PERM_ALL_V2: u32 = (1 << 14) - 1;

pub const PERM_NAMES: &[(&str, u32)] = &[
    ("view", PERM_VIEW),
    ("join", PERM_JOIN),
    ("speak", PERM_SPEAK),
    ("send", PERM_SEND),
    ("attach", PERM_ATTACH),
    ("manage_rooms", PERM_MANAGE_ROOMS),
    ("kick", PERM_KICK),
    ("ban", PERM_BAN),
    ("mute", PERM_MUTE),
    ("manage_roles", PERM_MANAGE_ROLES),
    ("manage_bots", PERM_MANAGE_BOTS),
    ("move", PERM_MOVE),
    ("create_rooms", PERM_CREATE_ROOMS),
    ("invite", PERM_INVITE),
    ("manage_messages", PERM_MANAGE_MESSAGES),
    ("assign_roles", PERM_ASSIGN_ROLES),
    ("edit_home", PERM_EDIT_HOME),
    ("post_home", PERM_POST_HOME),
    ("add_widgets", PERM_ADD_WIDGETS),
    ("write_bot_scripts", PERM_WRITE_BOT_SCRIPTS),
    ("mention_everyone", PERM_MENTION_EVERYONE),
];

pub fn perm_name(bit: u32) -> Option<&'static str> {
    PERM_NAMES.iter().find(|(_, b)| *b == bit).map(|(n, _)| *n)
}

pub fn parse_perm(name: &str) -> Option<u32> {
    PERM_NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        .map(|(_, b)| *b)
}

pub const MEMBER_PERMS: u32 =
    PERM_VIEW | PERM_JOIN | PERM_SPEAK | PERM_SEND | PERM_ATTACH;
pub const GUEST_PERMS: u32 = PERM_VIEW | PERM_JOIN;
pub const MOD_PERMS: u32 =
    MEMBER_PERMS | PERM_KICK | PERM_MUTE | PERM_MOVE | PERM_CREATE_ROOMS | PERM_MANAGE_MESSAGES | PERM_MENTION_EVERYONE;
pub const ADMIN_PERMS: u32 = PERM_ALL;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub id: u32,
    pub name: String,
    pub builtin: bool,
    pub permissions: u32,
}

impl Role {
    pub fn owner() -> Self {
        Self {
            id: ROLE_OWNER,
            name: "Owner".into(),
            builtin: true,
            permissions: PERM_ALL,
        }
    }
    pub fn admin() -> Self {
        Self {
            id: ROLE_ADMIN,
            name: "Admin".into(),
            builtin: true,
            permissions: PERM_ALL,
        }
    }
    pub fn moderator() -> Self {
        Self {
            id: ROLE_MODERATOR,
            name: "Moderator".into(),
            builtin: true,
            permissions: MOD_PERMS,
        }
    }
    pub fn member() -> Self {
        Self {
            id: ROLE_MEMBER,
            name: "Member".into(),
            builtin: true,
            permissions: MEMBER_PERMS,
        }
    }
    pub fn guest() -> Self {
        Self {
            id: ROLE_GUEST,
            name: "Guest".into(),
            builtin: true,
            permissions: GUEST_PERMS,
        }
    }
}

pub fn builtin_roles() -> Vec<Role> {
    vec![
        Role::owner(),
        Role::admin(),
        Role::moderator(),
        Role::member(),
        Role::guest(),
    ]
}

/// A per-room replacement for a subset of a role's space permissions.
/// Bits in `mask` are taken from `permissions`; other bits fall back to the
/// space-level role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomOverride {
    pub room_id: u32,
    pub role_id: u32,
    pub permissions: u32,
    pub mask: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleAssignment {
    pub fingerprint: String,
    pub role_id: u32,
}

/// Host-authored snapshot of roles, assignments, overrides, bans, mutes,
/// and which fingerprints are bots. Broadcast to the group like RoomState.
///
/// The lists keep their order (it is the wire and file order). Every change
/// goes through a method, which keeps hash indexes over them in step, so a
/// lookup costs the same with 10 members or 50 000.
#[derive(Clone, Debug)]
pub struct RoleState {
    pub roles: Vec<Role>,
    assignments: Vec<RoleAssignment>,
    overrides: Vec<RoomOverride>,
    banned: Vec<String>,
    muted: Vec<String>,
    bots: Vec<String>,
    /// Owner's device fingerprint (always treated as Owner).
    pub owner_fingerprint: String,
    /// Granted bot scopes (deny by default: missing means 0).
    bot_scopes: Vec<(String, u32)>,
    /// Members let into one room whatever their role: (room, fingerprint).
    /// A guest may view, join, send and attach there (a support ticket).
    room_guests: Vec<(u32, String)>,
    index: RoleIndex,
}

/// What a room guest may do in that room.
pub const GUEST_ROOM_PERMS: u32 = PERM_VIEW | PERM_JOIN | PERM_SEND | PERM_ATTACH;

/// Lookups over [`RoleState`]'s lists; derived, never sent or saved.
#[derive(Clone, Debug, Default)]
struct RoleIndex {
    /// Fingerprint → position in `assignments`.
    assignment: HashMap<String, usize>,
    /// (room, role) → position in `overrides`.
    overrides: HashMap<(u32, u32), usize>,
    banned: HashSet<String>,
    muted: HashSet<String>,
    bots: HashSet<String>,
    /// Fingerprint → position in `bot_scopes`.
    bot_scopes: HashMap<String, usize>,
    room_guests: HashSet<(u32, String)>,
}

impl RoleIndex {
    fn build(s: &RoleState) -> Self {
        Self {
            assignment: s.assignments.iter().enumerate().map(|(i, a)| (a.fingerprint.clone(), i)).collect(),
            overrides: s.overrides.iter().enumerate().map(|(i, o)| ((o.room_id, o.role_id), i)).collect(),
            banned: s.banned.iter().cloned().collect(),
            muted: s.muted.iter().cloned().collect(),
            bots: s.bots.iter().cloned().collect(),
            bot_scopes: s.bot_scopes.iter().enumerate().map(|(i, (f, _))| (f.clone(), i)).collect(),
            room_guests: s.room_guests.iter().cloned().collect(),
        }
    }
}

/// Two states are equal when their contents are; the index is derived.
impl PartialEq for RoleState {
    fn eq(&self, o: &Self) -> bool {
        self.roles == o.roles
            && self.assignments == o.assignments
            && self.overrides == o.overrides
            && self.banned == o.banned
            && self.muted == o.muted
            && self.bots == o.bots
            && self.owner_fingerprint == o.owner_fingerprint
            && self.bot_scopes == o.bot_scopes
            && self.room_guests == o.room_guests
    }
}

impl Eq for RoleState {}

impl Default for RoleState {
    fn default() -> Self {
        Self {
            roles: builtin_roles(),
            assignments: Vec::new(),
            overrides: Vec::new(),
            banned: Vec::new(),
            muted: Vec::new(),
            bots: Vec::new(),
            owner_fingerprint: String::new(),
            bot_scopes: Vec::new(),
            room_guests: Vec::new(),
            index: RoleIndex::default(),
        }
    }
}

impl RoleState {
    pub fn for_owner(owner_fingerprint: impl Into<String>) -> Self {
        Self {
            owner_fingerprint: owner_fingerprint.into(),
            ..Self::default()
        }
    }

    /// Rebuild the indexes after a list lost entries (positions moved).
    fn reindex(&mut self) {
        self.index = RoleIndex::build(self);
    }

    pub fn assignments(&self) -> &[RoleAssignment] {
        &self.assignments
    }

    pub fn overrides(&self) -> &[RoomOverride] {
        &self.overrides
    }

    pub fn banned(&self) -> &[String] {
        &self.banned
    }

    pub fn muted(&self) -> &[String] {
        &self.muted
    }

    pub fn bots(&self) -> &[String] {
        &self.bots
    }

    pub fn bot_scopes(&self) -> &[(String, u32)] {
        &self.bot_scopes
    }

    pub fn role(&self, id: u32) -> Option<&Role> {
        self.roles.iter().find(|r| r.id == id)
    }

    pub fn role_mut(&mut self, id: u32) -> Option<&mut Role> {
        self.roles.iter_mut().find(|r| r.id == id)
    }

    pub fn role_id_of(&self, fingerprint: &str) -> u32 {
        if !self.owner_fingerprint.is_empty() && fingerprint == self.owner_fingerprint {
            return ROLE_OWNER;
        }
        self.index
            .assignment
            .get(fingerprint)
            .map(|&i| self.assignments[i].role_id)
            .unwrap_or(ROLE_MEMBER)
    }

    pub fn is_bot(&self, fingerprint: &str) -> bool {
        self.index.bots.contains(fingerprint)
    }

    pub fn is_banned(&self, fingerprint: &str) -> bool {
        self.index.banned.contains(fingerprint)
    }

    pub fn is_muted(&self, fingerprint: &str) -> bool {
        self.index.muted.contains(fingerprint)
    }

    fn role_perms(&self, role_id: u32) -> u32 {
        if role_id == ROLE_OWNER {
            return PERM_ALL;
        }
        self.role(role_id).map(|r| r.permissions).unwrap_or(MEMBER_PERMS)
    }

    pub fn space_perms(&self, fingerprint: &str) -> u32 {
        self.role_perms(self.role_id_of(fingerprint))
    }

    pub fn effective(&self, fingerprint: &str, room_id: Option<u32>) -> u32 {
        let base = self.effective_for_role(self.role_id_of(fingerprint), room_id);
        match room_id {
            Some(r) if self.is_room_guest(r, fingerprint) => base | GUEST_ROOM_PERMS,
            _ => base,
        }
    }

    pub fn is_room_guest(&self, room_id: u32, fingerprint: &str) -> bool {
        !self.room_guests.is_empty() && self.index.room_guests.contains(&(room_id, fingerprint.to_string()))
    }

    pub fn room_guests(&self) -> &[(u32, String)] {
        &self.room_guests
    }

    /// Let a member into one room whatever their role, or not.
    pub fn set_room_guest(&mut self, room_id: u32, fingerprint: String, on: bool) {
        let key = (room_id, fingerprint);
        if on {
            if self.index.room_guests.insert(key.clone()) {
                self.room_guests.push(key);
            }
        } else if self.index.room_guests.remove(&key) {
            self.room_guests.retain(|g| *g != key);
        }
    }

    /// What a role may do, in a room or space-wide. Everyone with the same
    /// role has the same permissions, so callers that check many members
    /// can work per role.
    pub fn effective_for_role(&self, role_id: u32, room_id: Option<u32>) -> u32 {
        // Owner always keeps every bit, even under a room override.
        if role_id == ROLE_OWNER {
            return PERM_ALL;
        }
        let mut perms = self.role_perms(role_id);
        if let Some(room_id) = room_id {
            if let Some(&i) = self.index.overrides.get(&(room_id, role_id)) {
                let ov = &self.overrides[i];
                perms = (perms & !ov.mask) | (ov.permissions & ov.mask);
            }
        }
        perms
    }

    pub fn has(&self, fingerprint: &str, room_id: Option<u32>, bit: u32) -> bool {
        self.effective(fingerprint, room_id) & bit == bit
    }

    pub fn set_assignment(&mut self, fingerprint: String, role_id: u32) -> Result<()> {
        if fingerprint == self.owner_fingerprint {
            return Err(Error::protocol("the owner role cannot be reassigned"));
        }
        if self.role(role_id).is_none() {
            return Err(Error::protocol("unknown role"));
        }
        if role_id == ROLE_OWNER {
            return Err(Error::protocol("cannot assign the Owner role"));
        }
        if let Some(&i) = self.index.assignment.get(&fingerprint) {
            self.assignments[i].role_id = role_id;
        } else {
            self.index.assignment.insert(fingerprint.clone(), self.assignments.len());
            self.assignments.push(RoleAssignment { fingerprint, role_id });
        }
        Ok(())
    }

    pub fn set_override(&mut self, ov: RoomOverride) -> Result<()> {
        if self.role(ov.role_id).is_none() {
            return Err(Error::protocol("unknown role"));
        }
        if ov.role_id == ROLE_OWNER {
            return Err(Error::protocol("cannot override the Owner role"));
        }
        let key = (ov.room_id, ov.role_id);
        if let Some(&i) = self.index.overrides.get(&key) {
            self.overrides[i] = ov;
        } else {
            self.index.overrides.insert(key, self.overrides.len());
            self.overrides.push(ov);
        }
        Ok(())
    }

    pub fn clear_override(&mut self, room_id: u32, role_id: u32) {
        if self.index.overrides.contains_key(&(room_id, role_id)) {
            self.overrides.retain(|o| !(o.room_id == room_id && o.role_id == role_id));
            self.reindex();
        }
    }

    /// Drop every override for a room (the room was deleted). Returns
    /// whether there were any.
    pub fn clear_room_overrides(&mut self, room_id: u32) -> bool {
        let before = self.overrides.len() + self.room_guests.len();
        self.overrides.retain(|o| o.room_id != room_id);
        self.room_guests.retain(|(r, _)| *r != room_id);
        let changed = self.overrides.len() + self.room_guests.len() != before;
        if changed {
            self.reindex();
        }
        changed
    }

    pub fn add_custom_role(&mut self, name: &str, permissions: u32) -> Result<u32> {
        let name = normalize_role_name(name)?;
        let custom = self
            .roles
            .iter()
            .filter(|r| !r.builtin)
            .count();
        if custom >= MAX_CUSTOM_ROLES {
            return Err(Error::protocol("too many custom roles"));
        }
        let id = self
            .roles
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(CUSTOM_ROLE_START - 1)
            .saturating_add(1)
            .max(CUSTOM_ROLE_START);
        self.roles.push(Role {
            id,
            name,
            builtin: false,
            permissions: permissions & PERM_ALL,
        });
        Ok(id)
    }

    pub fn update_role(&mut self, id: u32, name: Option<String>, permissions: Option<u32>) -> Result<()> {
        if id == ROLE_OWNER {
            return Err(Error::protocol("the Owner role cannot be edited"));
        }
        let role = self
            .role_mut(id)
            .ok_or_else(|| Error::protocol("unknown role"))?;
        if let Some(name) = name {
            role.name = normalize_role_name(&name)?;
        }
        if let Some(p) = permissions {
            if role.builtin && id == ROLE_ADMIN {
                // Admin stays fully privileged.
                role.permissions = PERM_ALL;
            } else {
                role.permissions = p & PERM_ALL;
            }
        }
        Ok(())
    }

    pub fn delete_role(&mut self, id: u32) -> Result<()> {
        let role = self
            .role(id)
            .ok_or_else(|| Error::protocol("unknown role"))?;
        if role.builtin {
            return Err(Error::protocol("built-in roles cannot be deleted"));
        }
        self.roles.retain(|r| r.id != id);
        self.overrides.retain(|o| o.role_id != id);
        for a in &mut self.assignments {
            if a.role_id == id {
                a.role_id = ROLE_MEMBER;
            }
        }
        self.reindex();
        Ok(())
    }

    pub fn ban(&mut self, fingerprint: String) -> Result<()> {
        if fingerprint == self.owner_fingerprint {
            return Err(Error::protocol("the owner cannot be banned"));
        }
        if self.index.banned.insert(fingerprint.clone()) {
            self.banned.push(fingerprint);
        }
        Ok(())
    }

    pub fn unban(&mut self, fingerprint: &str) {
        if self.index.banned.remove(fingerprint) {
            self.banned.retain(|b| b != fingerprint);
        }
    }

    pub fn set_muted(&mut self, fingerprint: String, muted: bool) -> Result<()> {
        if fingerprint == self.owner_fingerprint && muted {
            return Err(Error::protocol("the owner cannot be server-muted"));
        }
        if muted {
            if self.index.muted.insert(fingerprint.clone()) {
                self.muted.push(fingerprint);
            }
        } else if self.index.muted.remove(&fingerprint) {
            self.muted.retain(|b| b != &fingerprint);
        }
        Ok(())
    }

    pub fn mark_bot(&mut self, fingerprint: String) {
        if self.index.bots.insert(fingerprint.clone()) {
            self.bots.push(fingerprint);
        }
    }

    /// Grant scopes. Nothing is granted unless the host lists it here.
    pub fn set_bot_scopes(&mut self, fingerprint: String, scopes: u32) {
        self.mark_bot(fingerprint.clone());
        if let Some(&i) = self.index.bot_scopes.get(&fingerprint) {
            self.bot_scopes[i].1 = scopes;
        } else {
            self.index.bot_scopes.insert(fingerprint.clone(), self.bot_scopes.len());
            self.bot_scopes.push((fingerprint, scopes));
        }
    }

    pub fn bot_scopes_of(&self, fingerprint: &str) -> u32 {
        self.index
            .bot_scopes
            .get(fingerprint)
            .map(|&i| self.bot_scopes[i].1)
            .unwrap_or(0)
    }

    pub fn bot_has_scope(&self, fingerprint: &str, needed: u32) -> bool {
        if !self.is_bot(fingerprint) {
            return true;
        }
        crate::bots::has_scope(self.bot_scopes_of(fingerprint), needed)
    }
}

pub fn normalize_role_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(Error::protocol("role name is empty"));
    }
    if n.len() > MAX_ROLE_NAME_BYTES {
        return Err(Error::protocol("role name must be 1 to 32 bytes"));
    }
    if n.chars().any(|c| c.is_control()) {
        return Err(Error::protocol("role name contains control characters"));
    }
    Ok(n.to_string())
}

/// A request the host re-checks and then applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModOp {
    Kick {
        leaf: u32,
    },
    Ban {
        leaf: u32,
    },
    Unban {
        fingerprint: String,
    },
    ServerMute {
        leaf: u32,
        muted: bool,
    },
    Move {
        leaf: u32,
        room_id: u32,
    },
    SetRole {
        leaf: u32,
        role_id: u32,
    },
    CreateRole {
        name: String,
        permissions: u32,
    },
    UpdateRole {
        id: u32,
        name: Option<String>,
        permissions: Option<u32>,
    },
    DeleteRole {
        id: u32,
    },
    SetOverride {
        room_id: u32,
        role_id: u32,
        permissions: u32,
        mask: u32,
    },
    ClearOverride {
        room_id: u32,
        role_id: u32,
    },
    /// Let a member into one room whatever their role (a ticket), or not.
    SetRoomGuest {
        room_id: u32,
        leaf: u32,
        on: bool,
    },
}

/// The permission the actor must hold to perform `op`. Room-scoped ops use
/// the target room when provided.
pub fn required_perm(op: &ModOp) -> (u32, Option<u32>) {
    match op {
        ModOp::Kick { .. } => (PERM_KICK, None),
        ModOp::Ban { .. } | ModOp::Unban { .. } => (PERM_BAN, None),
        ModOp::ServerMute { .. } => (PERM_MUTE, None),
        ModOp::Move { room_id, .. } => (PERM_MOVE, Some(*room_id)),
        ModOp::SetRole { .. } => (PERM_ASSIGN_ROLES, None),
        ModOp::CreateRole { .. }
        | ModOp::UpdateRole { .. }
        | ModOp::DeleteRole { .. }
        | ModOp::SetOverride { .. }
        | ModOp::ClearOverride { .. } => (PERM_MANAGE_ROLES, None),
        ModOp::SetRoomGuest { room_id, .. } => (PERM_MANAGE_ROOMS, Some(*room_id)),
    }
}

/// An actor cannot moderate a target whose space role is equal or higher
/// (Owner > Admin > Moderator > everything else). The owner is never a
/// valid target.
/// How much authority a role carries. Custom roles rank with ordinary members.
pub fn role_rank(role_id: u32) -> u8 {
    match role_id {
        ROLE_OWNER => 4,
        ROLE_ADMIN => 3,
        ROLE_MODERATOR => 2,
        _ => 1,
    }
}

/// Whether `actor` may create or change a role, give it out, or set an
/// override for it. Nobody hands out a permission they do not hold, and
/// nobody changes a role at or above their own.
pub fn can_manage_role(state: &RoleState, actor: &str, role_id: Option<u32>, grants: u32) -> bool {
    if !state.owner_fingerprint.is_empty() && actor == state.owner_fingerprint {
        return true;
    }
    if grants & !state.effective(actor, None) != 0 {
        return false;
    }
    role_id.is_none_or(|id| role_rank(state.role_id_of(actor)) > role_rank(id))
}

pub fn can_moderate_target(state: &RoleState, actor: &str, target: &str) -> bool {
    if actor == target {
        return false;
    }
    if target == state.owner_fingerprint {
        return false;
    }
    let rank = |id: u32| match id {
        ROLE_OWNER => 4,
        ROLE_ADMIN => 3,
        ROLE_MODERATOR => 2,
        _ => 1,
    };
    rank(state.role_id_of(actor)) > rank(state.role_id_of(target))
}

fn put_bytes(buf: &mut Vec<u8>, b: &[u8]) {
    buf.extend_from_slice(&(b.len() as u32).to_be_bytes());
    buf.extend_from_slice(b);
}

fn take_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated role field"));
    }
    let n = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if *pos + n > data.len() {
        return Err(Error::protocol("truncated role field body"));
    }
    let s = &data[*pos..*pos + n];
    *pos += n;
    Ok(s)
}

/// Most entries a role state's member lists may hold on the wire (role
/// assignments, bans, mutes, bots). The message length bounds them first.
pub const MAX_LISTED: usize = 1 << 20;

impl RoleState {
    /// Drop repeated entries (first one wins), so positions in the indexes
    /// are unique.
    fn dedup(&mut self) {
        let mut seen = HashSet::new();
        self.assignments.retain(|a| seen.insert(a.fingerprint.clone()));
        let mut seen = HashSet::new();
        self.overrides.retain(|o| seen.insert((o.room_id, o.role_id)));
        for list in [&mut self.banned, &mut self.muted, &mut self.bots] {
            let mut seen = HashSet::new();
            list.retain(|f| seen.insert(f.clone()));
        }
        let mut seen = HashSet::new();
        self.bot_scopes.retain(|(f, _)| seen.insert(f.clone()));
        let mut seen = HashSet::new();
        self.room_guests.retain(|g| seen.insert(g.clone()));
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&(self.roles.len() as u32).to_be_bytes());
        for r in &self.roles {
            p.extend_from_slice(&r.id.to_be_bytes());
            put_bytes(&mut p, r.name.as_bytes());
            p.push(if r.builtin { 1 } else { 0 });
            p.extend_from_slice(&r.permissions.to_be_bytes());
        }
        p.extend_from_slice(&(self.assignments.len() as u32).to_be_bytes());
        for a in &self.assignments {
            put_bytes(&mut p, a.fingerprint.as_bytes());
            p.extend_from_slice(&a.role_id.to_be_bytes());
        }
        p.extend_from_slice(&(self.overrides.len() as u32).to_be_bytes());
        for o in &self.overrides {
            p.extend_from_slice(&o.room_id.to_be_bytes());
            p.extend_from_slice(&o.role_id.to_be_bytes());
            p.extend_from_slice(&o.permissions.to_be_bytes());
            p.extend_from_slice(&o.mask.to_be_bytes());
        }
        let lists = [&self.banned, &self.muted, &self.bots];
        for list in lists {
            p.extend_from_slice(&(list.len() as u32).to_be_bytes());
            for s in list {
                put_bytes(&mut p, s.as_bytes());
            }
        }
        put_bytes(&mut p, self.owner_fingerprint.as_bytes());
        p.extend_from_slice(&(self.bot_scopes.len() as u32).to_be_bytes());
        for (fp, scopes) in &self.bot_scopes {
            put_bytes(&mut p, fp.as_bytes());
            p.extend_from_slice(&scopes.to_be_bytes());
        }
        p.extend_from_slice(&(self.room_guests.len() as u32).to_be_bytes());
        for (room, fp) in &self.room_guests {
            p.extend_from_slice(&room.to_be_bytes());
            put_bytes(&mut p, fp.as_bytes());
        }
        p
    }

    pub fn decode_body(data: &[u8]) -> Result<Self> {
        let mut pos = 0usize;
        let take_u32 = |pos: &mut usize| -> Result<u32> {
            if *pos + 4 > data.len() {
                return Err(Error::protocol("truncated role state"));
            }
            let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
            *pos += 4;
            Ok(v)
        };
        let n_raw = take_u32(&mut pos)?;
        // id + name length + flag + permissions, with an empty name.
        let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(pos), 13, 4096)?;
        let mut roles = Vec::with_capacity(n);
        for _ in 0..n {
            let id = take_u32(&mut pos)?;
            let name = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                .map_err(|_| Error::protocol("role name is not utf-8"))?;
            if pos >= data.len() {
                return Err(Error::protocol("truncated role flags"));
            }
            let builtin = data[pos] != 0;
            pos += 1;
            let permissions = take_u32(&mut pos)?;
            roles.push(Role {
                id,
                name,
                builtin,
                permissions,
            });
        }
        if roles.is_empty() {
            roles = builtin_roles();
        }
        let n_raw = take_u32(&mut pos)?;
        let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(pos), 8, MAX_LISTED)?;
        let mut assignments = Vec::with_capacity(n);
        for _ in 0..n {
            let fingerprint = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                .map_err(|_| Error::protocol("fingerprint is not utf-8"))?;
            let role_id = take_u32(&mut pos)?;
            assignments.push(RoleAssignment {
                fingerprint,
                role_id,
            });
        }
        let n_raw = take_u32(&mut pos)?;
        let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(pos), 16, 4096)?;
        let mut overrides = Vec::with_capacity(n);
        for _ in 0..n {
            overrides.push(RoomOverride {
                room_id: take_u32(&mut pos)?,
                role_id: take_u32(&mut pos)?,
                permissions: take_u32(&mut pos)?,
                mask: take_u32(&mut pos)?,
            });
        }
        let take_list = |pos: &mut usize| -> Result<Vec<String>> {
            let n_raw = take_u32(pos)?;
            let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(*pos), 4, MAX_LISTED)?;
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                out.push(
                    String::from_utf8(take_bytes(data, pos)?.to_vec())
                        .map_err(|_| Error::protocol("fingerprint is not utf-8"))?,
                );
            }
            Ok(out)
        };
        let banned = take_list(&mut pos)?;
        let muted = take_list(&mut pos)?;
        let bots = take_list(&mut pos)?;
        let owner_fingerprint = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
            .map_err(|_| Error::protocol("owner fingerprint is not utf-8"))?;
        let mut bot_scopes = Vec::new();
        if pos < data.len() {
            let n_raw = take_u32(&mut pos)?;
            let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(pos), 8, MAX_LISTED)?;
            for _ in 0..n {
                let fp = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("bot fingerprint is not utf-8"))?;
                let scopes = take_u32(&mut pos)?;
                bot_scopes.push((fp, scopes));
            }
        }
        let mut room_guests = Vec::new();
        if pos < data.len() {
            let n_raw = take_u32(&mut pos)?;
            let n = crate::protocol::cap_count(n_raw, data.len().saturating_sub(pos), 8, MAX_LISTED)?;
            for _ in 0..n {
                let room = take_u32(&mut pos)?;
                let fp = String::from_utf8(take_bytes(data, &mut pos)?.to_vec()).map_err(|_| Error::protocol("guest fingerprint is not utf-8"))?;
                room_guests.push((room, fp));
            }
        }
        let mut state = Self {
            roles,
            assignments,
            overrides,
            banned,
            muted,
            bots,
            owner_fingerprint,
            bot_scopes,
            room_guests,
            index: RoleIndex::default(),
        };
        // A sender may repeat an entry; keep the first, like the methods do.
        state.dedup();
        state.reindex();
        Ok(state)
    }
}

impl ModOp {
    pub fn encode_body(&self) -> Vec<u8> {
        let mut p = Vec::new();
        match self {
            ModOp::Kick { leaf } => {
                p.push(1);
                p.extend_from_slice(&leaf.to_be_bytes());
            }
            ModOp::Ban { leaf } => {
                p.push(2);
                p.extend_from_slice(&leaf.to_be_bytes());
            }
            ModOp::Unban { fingerprint } => {
                p.push(3);
                put_bytes(&mut p, fingerprint.as_bytes());
            }
            ModOp::ServerMute { leaf, muted } => {
                p.push(4);
                p.extend_from_slice(&leaf.to_be_bytes());
                p.push(if *muted { 1 } else { 0 });
            }
            ModOp::Move { leaf, room_id } => {
                p.push(5);
                p.extend_from_slice(&leaf.to_be_bytes());
                p.extend_from_slice(&room_id.to_be_bytes());
            }
            ModOp::SetRole { leaf, role_id } => {
                p.push(6);
                p.extend_from_slice(&leaf.to_be_bytes());
                p.extend_from_slice(&role_id.to_be_bytes());
            }
            ModOp::CreateRole { name, permissions } => {
                p.push(7);
                put_bytes(&mut p, name.as_bytes());
                p.extend_from_slice(&permissions.to_be_bytes());
            }
            ModOp::UpdateRole {
                id,
                name,
                permissions,
            } => {
                p.push(8);
                p.extend_from_slice(&id.to_be_bytes());
                match name {
                    Some(n) => {
                        p.push(1);
                        put_bytes(&mut p, n.as_bytes());
                    }
                    None => p.push(0),
                }
                match permissions {
                    Some(v) => {
                        p.push(1);
                        p.extend_from_slice(&v.to_be_bytes());
                    }
                    None => p.push(0),
                }
            }
            ModOp::DeleteRole { id } => {
                p.push(9);
                p.extend_from_slice(&id.to_be_bytes());
            }
            ModOp::SetOverride {
                room_id,
                role_id,
                permissions,
                mask,
            } => {
                p.push(10);
                p.extend_from_slice(&room_id.to_be_bytes());
                p.extend_from_slice(&role_id.to_be_bytes());
                p.extend_from_slice(&permissions.to_be_bytes());
                p.extend_from_slice(&mask.to_be_bytes());
            }
            ModOp::ClearOverride { room_id, role_id } => {
                p.push(11);
                p.extend_from_slice(&room_id.to_be_bytes());
                p.extend_from_slice(&role_id.to_be_bytes());
            }
            ModOp::SetRoomGuest { room_id, leaf, on } => {
                p.push(12);
                p.extend_from_slice(&room_id.to_be_bytes());
                p.extend_from_slice(&leaf.to_be_bytes());
                p.push(u8::from(*on));
            }
        }
        p
    }

    pub fn decode_body(data: &[u8]) -> Result<Self> {
        if data.is_empty() {
            return Err(Error::protocol("empty moderation op"));
        }
        let tag = data[0];
        let mut pos = 1usize;
        let take_u32 = |pos: &mut usize| -> Result<u32> {
            if *pos + 4 > data.len() {
                return Err(Error::protocol("truncated moderation op"));
            }
            let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
            *pos += 4;
            Ok(v)
        };
        match tag {
            1 => Ok(ModOp::Kick {
                leaf: take_u32(&mut pos)?,
            }),
            2 => Ok(ModOp::Ban {
                leaf: take_u32(&mut pos)?,
            }),
            3 => {
                let fingerprint = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("fingerprint is not utf-8"))?;
                Ok(ModOp::Unban { fingerprint })
            }
            4 => {
                let leaf = take_u32(&mut pos)?;
                if pos >= data.len() {
                    return Err(Error::protocol("truncated mute op"));
                }
                Ok(ModOp::ServerMute {
                    leaf,
                    muted: data[pos] != 0,
                })
            }
            5 => Ok(ModOp::Move {
                leaf: take_u32(&mut pos)?,
                room_id: take_u32(&mut pos)?,
            }),
            6 => Ok(ModOp::SetRole {
                leaf: take_u32(&mut pos)?,
                role_id: take_u32(&mut pos)?,
            }),
            7 => {
                let name = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("role name is not utf-8"))?;
                Ok(ModOp::CreateRole {
                    name,
                    permissions: take_u32(&mut pos)?,
                })
            }
            8 => {
                let id = take_u32(&mut pos)?;
                if pos >= data.len() {
                    return Err(Error::protocol("truncated update role"));
                }
                let name = if data[pos] == 1 {
                    pos += 1;
                    Some(
                        String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                            .map_err(|_| Error::protocol("role name is not utf-8"))?,
                    )
                } else {
                    pos += 1;
                    None
                };
                if pos >= data.len() {
                    return Err(Error::protocol("truncated update role perms"));
                }
                let permissions = if data[pos] == 1 {
                    pos += 1;
                    Some(take_u32(&mut pos)?)
                } else {
                    None
                };
                Ok(ModOp::UpdateRole {
                    id,
                    name,
                    permissions,
                })
            }
            9 => Ok(ModOp::DeleteRole {
                id: take_u32(&mut pos)?,
            }),
            10 => Ok(ModOp::SetOverride {
                room_id: take_u32(&mut pos)?,
                role_id: take_u32(&mut pos)?,
                permissions: take_u32(&mut pos)?,
                mask: take_u32(&mut pos)?,
            }),
            11 => Ok(ModOp::ClearOverride {
                room_id: take_u32(&mut pos)?,
                role_id: take_u32(&mut pos)?,
            }),
            12 => {
                let room_id = take_u32(&mut pos)?;
                let leaf = take_u32(&mut pos)?;
                let on = *data.get(pos).ok_or_else(|| Error::protocol("truncated moderation op"))? != 0;
                Ok(ModOp::SetRoomGuest { room_id, leaf, on })
            }
            other => Err(Error::protocol(format!("unknown moderation op {other}"))),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_always_has_everything() {
        let s = RoleState::for_owner("own");
        assert!(s.has("own", None, PERM_ALL));
        let mut s = s;
        s.set_override(RoomOverride {
            room_id: 2,
            role_id: ROLE_OWNER,
            permissions: 0,
            mask: PERM_ALL,
        })
        .unwrap_err();
        assert!(s.has("own", Some(2), PERM_BAN));
    }

    #[test]
    fn room_override_replaces_masked_bits() {
        let mut s = RoleState::for_owner("own");
        s.set_assignment("m".into(), ROLE_MEMBER).unwrap();
        assert!(s.has("m", Some(1), PERM_SEND));
        s.set_override(RoomOverride {
            room_id: 1,
            role_id: ROLE_MEMBER,
            permissions: 0,
            mask: PERM_SEND | PERM_ATTACH,
        })
        .unwrap();
        assert!(!s.has("m", Some(1), PERM_SEND));
        assert!(s.has("m", Some(1), PERM_VIEW));
        assert!(s.has("m", Some(2), PERM_SEND));
    }

    #[test]
    fn guest_cannot_kick() {
        let mut s = RoleState::for_owner("own");
        s.set_assignment("g".into(), ROLE_GUEST).unwrap();
        assert!(!s.has("g", None, PERM_KICK));
        assert!(s.has("g", None, PERM_VIEW));
        assert!(!s.has("g", None, PERM_SEND));
    }

    #[test]
    fn cannot_moderate_equal_or_higher() {
        let mut s = RoleState::for_owner("own");
        s.set_assignment("a".into(), ROLE_ADMIN).unwrap();
        s.set_assignment("b".into(), ROLE_ADMIN).unwrap();
        s.set_assignment("m".into(), ROLE_MEMBER).unwrap();
        assert!(!can_moderate_target(&s, "a", "own"));
        assert!(!can_moderate_target(&s, "a", "b"));
        assert!(can_moderate_target(&s, "a", "m"));
        assert!(can_moderate_target(&s, "own", "a"));
    }

    /// The indexes answer exactly what a scan of the lists would, through
    /// every kind of change and after decoding.
    fn assert_index_matches(s: &RoleState) {
        let fps = ["own", "a", "b", "c", "d", "bot1", "zz"];
        for fp in fps {
            let role = if fp == s.owner_fingerprint {
                ROLE_OWNER
            } else {
                s.assignments().iter().find(|x| x.fingerprint == fp).map(|x| x.role_id).unwrap_or(ROLE_MEMBER)
            };
            assert_eq!(s.role_id_of(fp), role, "{fp}");
            assert_eq!(s.is_banned(fp), s.banned().iter().any(|b| b == fp), "{fp}");
            assert_eq!(s.is_muted(fp), s.muted().iter().any(|b| b == fp), "{fp}");
            assert_eq!(s.is_bot(fp), s.bots().iter().any(|b| b == fp), "{fp}");
            let scopes = s.bot_scopes().iter().find(|(f, _)| f == fp).map(|(_, v)| *v).unwrap_or(0);
            assert_eq!(s.bot_scopes_of(fp), scopes, "{fp}");
            for room in [None, Some(1), Some(2)] {
                let mut want = if role == ROLE_OWNER { PERM_ALL } else { s.role(role).map(|r| r.permissions).unwrap_or(MEMBER_PERMS) };
                if let (Some(room), true) = (room, role != ROLE_OWNER) {
                    if let Some(o) = s.overrides().iter().find(|o| o.room_id == room && o.role_id == role) {
                        want = (want & !o.mask) | (o.permissions & o.mask);
                    }
                }
                assert_eq!(s.effective(fp, room), want, "{fp} {room:?}");
            }
        }
    }

    #[test]
    fn indexes_follow_every_change() {
        let mut s = RoleState::for_owner("own");
        let custom = s.add_custom_role("Crew", PERM_VIEW | PERM_JOIN).unwrap();
        s.set_assignment("a".into(), ROLE_MODERATOR).unwrap();
        s.set_assignment("b".into(), custom).unwrap();
        s.set_assignment("c".into(), ROLE_GUEST).unwrap();
        s.set_assignment("a".into(), ROLE_ADMIN).unwrap();
        s.set_override(RoomOverride { room_id: 1, role_id: custom, permissions: 0, mask: PERM_VIEW }).unwrap();
        s.set_override(RoomOverride { room_id: 2, role_id: ROLE_GUEST, permissions: PERM_SPEAK, mask: PERM_SPEAK }).unwrap();
        s.ban("c".into()).unwrap();
        s.ban("d".into()).unwrap();
        s.ban("c".into()).unwrap();
        s.set_muted("b".into(), true).unwrap();
        s.set_bot_scopes("bot1".into(), 7);
        s.set_bot_scopes("bot1".into(), 3);
        assert_index_matches(&s);
        assert_eq!(s.banned().len(), 2);

        s.unban("c");
        s.set_muted("b".into(), false).unwrap();
        s.clear_override(2, ROLE_GUEST);
        assert_index_matches(&s);
        s.delete_role(custom).unwrap();
        assert_index_matches(&s);
        assert_eq!(s.role_id_of("b"), ROLE_MEMBER);
        assert!(!s.clear_room_overrides(1), "deleting the role took its overrides");
        s.set_override(RoomOverride { room_id: 1, role_id: ROLE_GUEST, permissions: 0, mask: PERM_VIEW }).unwrap();
        assert!(s.clear_room_overrides(1));
        assert_index_matches(&s);

        let back = RoleState::decode_body(&s.encode_body()).unwrap();
        assert_eq!(back, s);
        assert_index_matches(&back);
    }

    #[test]
    fn decoding_keeps_the_first_of_repeated_entries() {
        let mut s = RoleState::for_owner("own");
        s.set_assignment("a".into(), ROLE_MODERATOR).unwrap();
        s.ban("d".into()).unwrap();
        // Forge repeats, as a careless or hostile sender might.
        s.assignments.push(RoleAssignment { fingerprint: "a".into(), role_id: ROLE_GUEST });
        s.banned.push("d".into());
        let back = RoleState::decode_body(&s.encode_body()).unwrap();
        assert_eq!(back.assignments().len(), 1);
        assert_eq!(back.role_id_of("a"), ROLE_MODERATOR);
        assert_eq!(back.banned().len(), 1);
        assert_index_matches(&back);
    }

    #[test]
    fn large_spaces_decode() {
        let mut s = RoleState::for_owner("own");
        for i in 0..20_000 {
            s.set_assignment(format!("member{i:05}"), ROLE_GUEST).unwrap();
        }
        for i in 0..6_000 {
            s.ban(format!("gone{i:05}")).unwrap();
        }
        let back = RoleState::decode_body(&s.encode_body()).unwrap();
        assert_eq!(back.assignments().len(), 20_000);
        assert_eq!(back.role_id_of("member19999"), ROLE_GUEST);
        assert!(back.is_banned("gone05999"));
    }
}

// ---- changes (protocol 2) ----

/// One change to who holds which role, who is banned, muted or a bot. The
/// host sends these instead of the whole [`RoleState`] when only they
/// changed, so a space of 20 000 members does not resend every assignment
/// to everyone whenever one person gets a role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleChange {
    Assign { fingerprint: String, role_id: u32 },
    Banned { fingerprint: String, on: bool },
    Muted { fingerprint: String, on: bool },
    /// Marked as a bot, with these scopes.
    Bot { fingerprint: String, scopes: u32 },
    Guest { room: u32, fingerprint: String, on: bool },
}

/// Most changes in one message; more is sent as the whole state.
pub const MAX_ROLE_CHANGES: usize = 4096;

impl RoleState {
    /// The changes from `self` to `next`, or `None` when something else
    /// changed (the roles themselves, room overrides, the owner, or anything
    /// taken away other than a ban or mute): then the whole state is sent.
    pub fn changes_to(&self, next: &RoleState) -> Option<Vec<RoleChange>> {
        if self.roles != next.roles || self.overrides != next.overrides || self.owner_fingerprint != next.owner_fingerprint {
            return None;
        }
        let mut out = Vec::new();
        for a in &self.assignments {
            if !next.index.assignment.contains_key(&a.fingerprint) {
                return None;
            }
        }
        for a in &next.assignments {
            let old = self.index.assignment.get(&a.fingerprint).map(|&i| self.assignments[i].role_id);
            if old != Some(a.role_id) {
                out.push(RoleChange::Assign { fingerprint: a.fingerprint.clone(), role_id: a.role_id });
            }
        }
        for (old, new, banned) in [(&self.index.banned, &next.index.banned, true), (&self.index.muted, &next.index.muted, false)] {
            let mk = |fingerprint: String, on: bool| if banned { RoleChange::Banned { fingerprint, on } } else { RoleChange::Muted { fingerprint, on } };
            let list = if banned { &next.banned } else { &next.muted };
            for f in list.iter().filter(|f| !old.contains(*f)) {
                out.push(mk(f.clone(), true));
            }
            let gone = if banned { &self.banned } else { &self.muted };
            for f in gone.iter().filter(|f| !new.contains(*f)) {
                out.push(mk(f.clone(), false));
            }
        }
        if self.bots.iter().any(|b| !next.index.bots.contains(b)) {
            return None;
        }
        for (room, f) in next.room_guests.iter().filter(|g| !self.index.room_guests.contains(*g)) {
            out.push(RoleChange::Guest { room: *room, fingerprint: f.clone(), on: true });
        }
        for (room, f) in self.room_guests.iter().filter(|g| !next.index.room_guests.contains(*g)) {
            out.push(RoleChange::Guest { room: *room, fingerprint: f.clone(), on: false });
        }
        for b in &next.bots {
            let scopes = next.bot_scopes_of(b);
            if !self.index.bots.contains(b) || self.bot_scopes_of(b) != scopes {
                out.push(RoleChange::Bot { fingerprint: b.clone(), scopes });
            }
        }
        (out.len() <= MAX_ROLE_CHANGES).then_some(out)
    }

    /// Apply changes the host sent. A change that does not fit (an unknown
    /// role, say) is skipped; the next full state puts things right.
    pub fn apply_changes(&mut self, changes: &[RoleChange]) {
        for c in changes {
            let _ = match c {
                RoleChange::Assign { fingerprint, role_id } => self.set_assignment(fingerprint.clone(), *role_id),
                RoleChange::Banned { fingerprint, on: true } => self.ban(fingerprint.clone()),
                RoleChange::Banned { fingerprint, on: false } => {
                    self.unban(fingerprint);
                    Ok(())
                }
                RoleChange::Muted { fingerprint, on } => self.set_muted(fingerprint.clone(), *on),
                RoleChange::Bot { fingerprint, scopes } => {
                    self.set_bot_scopes(fingerprint.clone(), *scopes);
                    Ok(())
                }
                RoleChange::Guest { room, fingerprint, on } => {
                    self.set_room_guest(*room, fingerprint.clone(), *on);
                    Ok(())
                }
            };
        }
    }
}

pub fn encode_role_changes(changes: &[RoleChange]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&(changes.len() as u32).to_be_bytes());
    for c in changes {
        let (tag, fp, n) = match c {
            RoleChange::Assign { fingerprint, role_id } => (1u8, fingerprint, *role_id),
            RoleChange::Banned { fingerprint, on } => (2, fingerprint, u32::from(*on)),
            RoleChange::Muted { fingerprint, on } => (3, fingerprint, u32::from(*on)),
            RoleChange::Bot { fingerprint, scopes } => (4, fingerprint, *scopes),
            RoleChange::Guest { room, fingerprint, on } => (if *on { 5 } else { 6 }, fingerprint, *room),
        };
        p.push(tag);
        put_bytes(&mut p, fp.as_bytes());
        p.extend_from_slice(&n.to_be_bytes());
    }
    p
}

pub fn decode_role_changes(data: &[u8]) -> Result<Vec<RoleChange>> {
    let mut pos = 0usize;
    if data.len() < 4 {
        return Err(Error::protocol("truncated role changes"));
    }
    let n_raw = u32::from_be_bytes(data[0..4].try_into().unwrap());
    pos += 4;
    // tag + length + value
    let n = crate::protocol::cap_count(n_raw, data.len() - pos, 9, MAX_ROLE_CHANGES)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let tag = *data.get(pos).ok_or_else(|| Error::protocol("truncated role change"))?;
        pos += 1;
        let fingerprint = String::from_utf8(take_bytes(data, &mut pos)?.to_vec()).map_err(|_| Error::protocol("fingerprint is not utf-8"))?;
        let v = data.get(pos..pos + 4).ok_or_else(|| Error::protocol("truncated role change"))?;
        let v = u32::from_be_bytes(v.try_into().unwrap());
        pos += 4;
        out.push(match tag {
            1 => RoleChange::Assign { fingerprint, role_id: v },
            2 => RoleChange::Banned { fingerprint, on: v != 0 },
            3 => RoleChange::Muted { fingerprint, on: v != 0 },
            4 => RoleChange::Bot { fingerprint, scopes: v },
            5 => RoleChange::Guest { room: v, fingerprint, on: true },
            6 => RoleChange::Guest { room: v, fingerprint, on: false },
            other => return Err(Error::protocol(format!("unknown role change {other}"))),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod change_tests {
    use super::*;

    #[test]
    fn small_changes_travel_as_changes_and_land_the_same() {
        let mut old = RoleState::for_owner("owner");
        for i in 0..100 {
            old.set_assignment(format!("fp{i}"), ROLE_MEMBER).unwrap();
        }
        old.ban("bad".into()).unwrap();
        let mut next = old.clone();
        next.set_assignment("fp7".into(), ROLE_MODERATOR).unwrap();
        next.set_assignment("new".into(), ROLE_GUEST).unwrap();
        next.unban("bad");
        next.set_muted("fp3".into(), true).unwrap();
        next.set_bot_scopes("botfp".into(), 3);
        next.set_room_guest(9, "fp4".into(), true);
        let changes = old.changes_to(&next).unwrap();
        assert_eq!(changes.len(), 6, "{changes:?}");
        let wire = decode_role_changes(&encode_role_changes(&changes)).unwrap();
        assert_eq!(wire, changes);
        let mut applied = old.clone();
        applied.apply_changes(&wire);
        assert_eq!(applied, next);
        assert!(applied.is_muted("fp3") && !applied.is_banned("bad") && applied.bot_has_scope("botfp", 1));
        // A guest may view, send and join in that room only.
        assert!(applied.has("fp4", Some(9), PERM_SEND) && !applied.has("fp4", Some(9), PERM_KICK));
        let mut hidden = applied.clone();
        hidden.set_override(RoomOverride { room_id: 9, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW | PERM_SEND }).unwrap();
        assert!(hidden.has("fp4", Some(9), PERM_VIEW), "a guest sees a node their role does not");
        assert!(!hidden.has("fp5", Some(9), PERM_VIEW));
        assert_eq!(RoleState::decode_body(&hidden.encode_body()).unwrap(), hidden);
        hidden.clear_room_overrides(9);
        assert!(!hidden.is_room_guest(9, "fp4"), "a deleted node's guests go");
    }

    #[test]
    fn other_changes_need_the_whole_state() {
        let old = RoleState::for_owner("owner");
        let mut next = old.clone();
        next.add_custom_role("Helpers", PERM_VIEW).unwrap();
        assert_eq!(old.changes_to(&next), None);
        assert_eq!(old.changes_to(&old.clone()), Some(Vec::new()));
        assert!(decode_role_changes(&[0, 0, 0, 9]).is_err(), "a count longer than the body");
    }
}
