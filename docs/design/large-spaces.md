# Large spaces: design

Status: accepted (November 2026). This changes parts of
[architecture.md](../architecture.md), which says so where it does.

## Goal

One host serves a space with **tens of thousands of members** (20k–50k
registered, 5k–20k online), hundreds of text rooms and hundreds of chat
messages a second at peak. Voice rooms stay small (8–16 people) but many run
at once. A host on one ordinary server should keep voice smooth while chat
is busy.

Today FreeSpeak is built for a few dozen people. An audit (November 2026)
found, in the order things break as a space grows:

| # | What | Breaks at |
|---|------|-----------|
| 1 | `MAX_HOST_CONNS = 64`; two OS threads per connection | 65 online |
| 2 | One core thread does decryption, routing, disk; an `fsync` per chat message; the whole MLS store rewritten every 500 ms and on every host send | ~100–500 msg/s total |
| 3 | Fan-out walks every connection per message, with linear role, ban and mute scans per recipient; every public message goes to every online member | ~1–2k online |
| 4 | Full room, role and policy state broadcast to everyone on every connect and room switch (O(online²) per event) | ~500–2k online, reconnect storms |
| 5 | One MLS group for the whole space: every join or leave is a commit every online member must process, Welcomes carry the whole tree, every commit glitches all voice | ~5–20k members |
| 6 | `list_members()` (walks the whole tree) on every message and voice packet, host and client | ~5k members |
| 7 | Client rebuilds the member list O(N²) every 400 ms; one shared chat buffer for all rooms | ~2–3k members |
| 8 | Chat history: one flat log, never served, pruned only at start | storage and catch-up |
| 9 | Every member auto-seated in the first voice room; voice keys routed to everyone | many voice rooms |
| 10 | Rate limiter loses state past 4096 senders; no slow mode; 192 MiB queue per slow peer | abuse at scale |

## Decisions

### 1. Tiered encryption (changes architecture.md)

The host is already a member of the space group and can read every room; the
FAQ and the privacy page say so. MLS on space text therefore protects nothing
that the per-connection channel encryption (`channel.rs`, ChaCha20-Poly1305
under keys from a signed, host-authenticated handshake) does not already
protect. It is also what stops working first at size (every join or leave is
an O(members) event for every online device and bumps the epoch every voice
room is keyed under).

From protocol version 2:

- **Space text rooms** travel over each member's encrypted connection to the
  host. The host authenticates the sender (it knows which device each
  connection belongs to) and stamps the author on fan-out. Joining or leaving
  the space is an admission change, not a group commit. Nothing about who can
  read what changes: the host and the members who may view a room, as today.
- **Voice rooms** keep per-sender SFrame keys, random and sealed with HPKE
  to each person in the room, as today (`voice_keys.rs`). The space group
  only ever proved who sent a key; from protocol 2 each key message is
  **signed with the sender's device key** instead, which proves the same
  without a group. The host relays sealed copies it cannot open, so it still
  cannot listen to a room it is not in, and a join or leave anywhere else no
  longer touches a voice room. A key is still replaced whenever someone
  leaves the room.
- **Screen shares** use the voice room's keys, as today.
- **DMs** run on a two-person space whose host is one of the two people
  (`friend.rs`), so the connection is already end to end between them.
  They follow the space path and need no group of their own.
- **Sealed rooms** (new, opt-in per room): a text room whose messages are an
  MLS group of exactly its members, without the host unless the host is one.
  For small private rooms (staff, moderation). Large public rooms cannot be
  sealed; the room settings say why.

The README and wiki keep the promise they can keep: connections are always
encrypted; voice, screen shares, DMs and sealed rooms are end-to-end
encrypted, away from the host; space text rooms are readable by the host, as
they always were.

### 2. No async runtime: an in-house readiness loop

architecture.md rules out Tokio, and that stays. Waiting on many sockets is
an OS API ("these are the computer; we call them"):

- `net/poll.rs`: a small readiness poller. `epoll` on Linux and Android,
  `kqueue` on macOS, `WSAPoll` on Windows (fine to a few thousand sockets;
  IOCP can replace it later behind the same interface).
- **N network threads** (one per core, at most 8), each owning a share of the
  connections, nonblocking sockets, per-connection read and write buffers.
  Connections no longer cost two OS threads.
- Per-connection outgoing queue capped at two of the largest frames
  (16 MiB; it was 192 MiB). Past it the connection is closed and the client
  resyncs. In protocol 2, droppable frames (presence, typing, occupancy) are
  coalesced and dropped first, so only a peer that has really stopped
  reading hits the cap.
- `MAX_HOST_CONNS` becomes a host setting (`max_connections`, default 20 000).

### 3. Split the core

| Thread | Owns |
|---|---|
| network (×N) | sockets, channel encryption, framing, outgoing queues |
| space | admission, rooms, roles, presence, routing tables |
| chat | message store, history, search, retention |
| voice relay | UDP, per-room seat index, SFrame ciphertext forwarding |
| store writer | batched, ordered disk writes |

Voice never waits on chat or disk: it reads only an immutable room-seat index
that the space thread swaps in (`Arc` snapshot) when seats change.

### 4. Routing tables instead of scans

- Roles, bans, mutes, bots: `HashMap`/`HashSet` keyed by member.
- **Viewer sets**: for every room, a bitset of the connections that may view
  it, rebuilt when roles, room permissions or bans change, not per message.
- **Member index**: `member id → (fingerprint, name, flags)`, updated on
  admission changes. `list_members()` is never on a hot path again.
- Payloads are serialized once and shared (`Arc<[u8]>`) across recipients;
  only the per-connection channel seal differs.

### 5. Subscriptions, not broadcast

A client says which rooms it is **watching** (open on screen, or pinned). The
host sends full messages for watched rooms, and for the rest only an unread
counter and mention flag, coalesced to at most once a second. Opening a room
fetches its recent history (decision 6). A 20k-member space with 300 msg/s
then costs each client what it actually reads.

Presence and occupancy are **deltas** ("member X went online", "member X
moved to voice room Y"), coalesced and rate-limited. Full snapshots go only to
the device that just connected, and the member list is paged: online members
first, then by name, fetched as the list scrolls.

### 6. Message store

A per-room store with an index, replacing the flat log for space text:

- **Segmented append-only files per room** (the existing CRC-32 record format,
  64 MiB segments) plus a small sparse index (message id → segment, offset)
  so "the 50 messages before id X" is a seek, not a scan. In-house, like the
  current log; no database engine.
- **Group commit**: the store writer `fsync`s at most every 50 ms, not per
  message. A crash loses at most the last 50 ms of acknowledged chat; the
  client resends unacknowledged messages on reconnect (they carry ids, so the
  host drops duplicates).
- **Retention** per room (keep forever, days, or a message count), applied by
  deleting whole segments while running, not by rereading the file at start.
- **History for members** is a per-room switch, off by default (the locked
  rule "history is not given to new members automatically" stays the
  default). A studio turns it on for its announcement and general rooms.
- **Search**: a per-room token index, built from the stored text, for members
  who may view the room and have history access.
- **Edits, deletes, reactions** are records in the same store, folded when
  history is served.

### 7. MLS where it stays

Only sealed rooms (a later phase) use MLS: small groups of exactly a room's
members. The ratchet-tree extension is off (the host serves the tree next to
the Welcome, so Welcomes stay small), commits are kept, paged, until every
member has passed them, and each group's state is saved only when it
changes. Member ids on the wire are host-assigned and never reused (a
removed member's MLS leaf was reused, and with it, for a while, what the
host kept under it).

### 8. Abuse controls

- Rate limits per member in a fixed array indexed by member slot (no map to
  overflow), per room (**slow mode**, a per-room switch with its own interval),
  and globally per host.
- Join rate limits (per invite and per host), so a leaked invite cannot add
  thousands of members a minute.
- Per-room maximum message length and attachment policy.

Every one of these is a host setting with its own switch, shown in Host
settings and documented in the wiki.

### 9. Voice

- No auto-seating: a member sits in a voice room when they choose one.
- Built-in voice rooms get a default seat cap of 25 (host setting per room,
  0 for no cap).
- Voice-key messages go only to that room's group.

### 10. The client

- Per-room message buffers (a ring per room) instead of one shared `Vec`.
- Member list: event-driven updates, virtualized (only visible rows exist),
  online members and the current room first.
- Batched local writes (no `fsync` per received message).

## Phases

Each phase is its own pull request, tested and benchmarked before the next.

1. **Hot paths without protocol changes**: role/ban/mute maps, member index,
   viewer sets, shared payloads, group-commit log writes, MLS store saved only
   when it changed, per-room client buffers and event-driven member list.
2. **Network layer**: readiness poller, network threads, capped queues,
   `max_connections` setting. Voice relay on its own thread.
3. **Protocol 2**: member ids that are never reused, text and state over the
   host connection, signed voice-key messages, deltas and snapshots,
   subscriptions and unread counters. A protocol-1 app that reaches a
   protocol-2 host is told plainly that it needs updating.
4. **Message store**: segments, index, history fetch, retention, search.
5. **Abuse controls and settings**: slow mode, join limits, seat caps.

Status (November 2026): phases 1 to 3 are done, with snapshots only to
the connecting device and seat and role changes for everyone else. Phase 4
stores messages per room (`chatstore.rs`) and serves history where a room
allows it, and subscriptions bring unread counts for rooms a device is
not showing (only rooms with history: the others always come in full).
Phase 5 adds slow mode, join limits per space and per invite, per-member
limits in an array indexed by member id, and a 25-seat default voice room
that stops auto-seating when full. The member list is on demand past
**Send the whole member list up to** (2000 members): a device signing in
gets the host and itself, asks for others (in batches, at most every 100 ms)
as it meets them in chat or voice, and pages through the list, online
members or all. Search: a word index per
room (`search.rs`), built from the newest 64 MiB of a room the first time
someone searches it and kept current, every word required, newest first,
only where the room keeps history for members. Still to come: per-room message length and attachment policy, and the load
generator.

A load generator (`freespeak-server loadtest`) drives a host with thousands
of simulated members (no audio devices, no GUI), so each phase can be
measured: how fast members join and sign in, messages per second sustained,
and fan-out latency (p50/p99). Memory per connection and voice jitter under
chat load are not measured yet.

First measurements (November 2026, one Windows PC running both the host and
every simulated member, release build, one room):

| Members | Joins/s | Sign-ins/s (all at once) | Messages/s in | Deliveries/s | Delivered | Fan-out p50 / p99 |
|---|---|---|---|---|---|---|
| 500 | 48 | 2 548 | 51 | 25 400 | 99.7% | 12 / 401 ms |
| 2 000 | 36 | 2 122 | 42 | 84 000 | 100% | 17 / 84 ms |

Joining is bound by the host's disk syncs (several per join, and the whole
admitted list rewritten), which the join limits (60 a minute by default)
keep far away; signing in, the storm after a restart, is not.
