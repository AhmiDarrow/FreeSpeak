# FreeSpeak wire format (version 1)

> This overview starts with the version 1 framing. Protocol 2 changes joining,
> membership, application frames, voice key messages and transfer manifests.
> Protocol 3 seals chat and files. See the [protocol implementation](../crates/freespeak-proto/src/protocol.rs)
> and [security review](security-review.md) for current behavior.

All multi-byte integers are unsigned big-endian.

## Frame header (UDP and TCP)

The same 30-byte header is used on every channel.

```
offset  size  field
     0     4  magic        "FSK1"  (0x46 0x53 0x4B 0x31)
     4     1  version      1
     5     1  channel      see below
     6     4  sender       member id (protocol 1: MLS leaf index), or 0xFFFFFFFF if unassigned
    10     8  epoch        0 in protocol 2 (protocol 1: MLS epoch)
    18     8  sequence     monotonic per sender and epoch
    26     4  payload_len  length of the following payload, in bytes
    30     n  payload
```

Maximum payload length is 8,388,608 bytes (8 MiB).

### Channels

| id   | name          | payload |
|------|---------------|---------|
| 0x01 | control       | a Control message (below) |
| 0x02 | mls           | protocol 1 only: an `MlsMessage` (Commit, public handshake) as TLS-serialized by OpenMLS |
| 0x03 | application   | an FSCH payload in the clear inside the device-to-host channel (protocol 1: inside an MLS application ciphertext) |
| 0x04 | voice         | 8-byte sender unix-ms, then an SFrame body (Opus packet) |

### TCP

A TCP stream is a sequence of length-prefixed frames:

```
u32 payload_length    # length of (header + payload), not including this u32
u8[payload_length]    # the header and payload above
```

The reader must reject lengths below 30 or above 30 + 8,388,608. A host connection that has not finished join or auth rejects lengths above 30 + 262,144 so an unauthenticated peer cannot force an 8 MiB allocation. Authenticated members keep the 8 MiB cap.

### UDP

A datagram is one header-plus-payload with no outer length prefix. Voice uses
UDP by default. After a client authenticates on TCP, the first UDP datagram
from that leaf binds the source address to the leaf at the host. The host
forwards voice ciphertext only to bound UDP peers, or over the existing TCP
session if a member has no UDP association (the TCP fallback). Spoofed sender
ids fail SFrame authentication at the receivers; the host also refuses UDP
from a leaf that has no authenticated TCP session.

A voice payload of 8 bytes or fewer is a bind/keepalive: the host associates
the address and does not forward it.

### Replay protection

Receivers (and the host, on application and voice frames) keep a 256-sequence
sliding window per `(sender, epoch)`. A sequence is accepted if it is newer
than the highest seen, or if it falls inside the window and has not already
been observed. Anything older than the window, or a duplicate, is dropped.
Voice and chat windows are the same structure; a membership change starts a
new epoch and therefore a new window.

### Stale voice

If `channel == 0x04` and the first 8 bytes of the payload, interpreted as a
unix millisecond timestamp, are more than 150 ms older than the reader's clock,
the frame is skipped. This hook exists in step 1 so the voice path can use it
without changing the header.

## Control messages

Control payloads start with `version` (u8, currently 1) and `type` (u8), then
type-specific fields. Byte strings are `u32 length` followed by that many bytes.

| type | name          | body |
|------|---------------|------|
| 1    | Hello         | `nonce[32]`, `host_public_key`, optional trailing `node u8` (0=chat, 1=speak, 2=combined). Older decoders ignore the byte; a missing byte means combined. |
| 2    | JoinRequest   | `invite_raw`, `key_package`, `device_public_key`, `pseudonym`, `signature` |
| 3    | JoinAccept    | `welcome`, `commit`, `group_id`, `your_leaf u32`, member list |
| 4    | JoinReject    | `reason` |
| 5    | Auth          | protocol 1 only: `device_public_key`, `last_epoch u64`, `signature` (protocol 2 uses Auth2) |
| 6    | AuthOk        | protocol 1 only: `leaf u32`, `epoch u64`, `group_id`, member list (protocol 2 uses AuthOk2) |
| 7    | AuthFail      | `reason` |
| 8    | Removed       | (empty) |

A member list is `u32 count`, then for each member: `leaf u32`, `pseudonym`,
`signature_key`.

JoinRequest signatures are Ed25519 over:

```
"freespeak-join-v1" || len(nonce) || nonce || len(invite_raw) || invite_raw
  || len(key_package) || key_package || pseudonym
```

Auth signatures are Ed25519 over:

```
"freespeak-auth-v1" || nonce || last_epoch
```

Protocol 2 signs in with Auth2 over `"freespeak-auth-v2" || nonce ||
host_public_key || space_id` instead.

In protocol 3, the Hello's trailing protocol byte is 3, and
JoinRequest2 (type 10) and Auth2 (type 12) end with a trailing protocol byte
of their own (missing means 2; not signed, since the channel is already open).
A protocol-3 host refuses anything below 3 with "This hub needs a newer
FreeSpeak. Update FreeSpeak to join."; a protocol-3 device refuses a host
below 3 ("This host runs an older FreeSpeak. Ask them to update."), and says
so more plainly for a hub it once signed in to on protocol 3.

The signed bytes of an invite never include conversation keys.

## Application inner plaintext

An application frame's payload (in protocol 1, the decrypted MLS message) starts with:

```
"FSCH"          4 bytes
type            u8  (see below)
timestamp_ms    u64
```

In protocol 3 the chat types (text 1, file 2, manifest 5, link preview 8, bot
and rich messages 16, sticker 17) travel only inside a sealed envelope (type
48, below), sealed to the readers of their room and signed by their author.
A bot may send them in the clear with its signature on the end (`u32 64`,
then an Ed25519 signature over `"freespeak-plain-v3" || len(space_id) ||
space_id || sender u32 || len(payload) || payload`), as may the publisher of a
game pack or theme manifest; receivers take nothing else in the clear. Names
(4) and avatars (3) are signed the same way under `"freespeak-profile-v3"`, and
receivers take one only if its time is newer than the last they took.

### Type 48 — sealed envelope

```
"FSCH" 48 ts_ms u64   the sender's clock (signed)
room        u32
kind        u8    1 post | 2 edit | 3 delete | 4 reaction | 5 file | 6 callback
msg_id      [16]  random (a card's own id)
target      [16]  the message an edit, delete or reaction changes; else zero
sender_seq  u64   rising per sender and room
key_id      [16]  the room lane it is sealed under; zero for a callback
mentions    u16 n, n x u32 member ids; flags u8 (bit 0: everyone)
file_hint   kind 5 only: transfer_id[16] total_len u64 chunk_size u32 chunk_count u32 flags u32
sealed      u32 len, ChaCha20-Poly1305 over the padded inner payload (a callback: HPKE to one member)
signature   u16 len (64), Ed25519 over "freespeak-sealed-v3" || space_id || sender || all of the above
```

The inner payload is one of the chat types above. Receivers check it names
the envelope's room, fits its kind, is about the message the target names,
and is within ten minutes of `ts_ms`; a manifest must match the hint. The
host reads only the header: it routes, limits, stores and counts unread
messages and mentions by it.

### Room keys and readers (types 49–58)

| type | name | from | body |
|------|------|------|------|
| 49 | box key | device | the device's X25519 key for the hub, signed; a newer `created` only |
| 50 | room key | reader | signed header (room, key_id, kind 1 generation / 2 step / 3 copy, parent, created, reason, recipients count and hash, link) and up to 1024 copies sealed to readers; the host keeps them as members' mailboxes |
| 51 | keys get | device | `since u64`: the copies in its mailbox |
| 52 | key ask | device | `room u32`, `key_id[16]`: passed to the room's online readers |
| 53 | key needed | host | `room u32`, member ids: give them the key. To a device itself about itself: a key is coming. Room 0, no members: the mailbox was all sent |
| 54 | chain get | device | `room u32`, `from[16]` |
| 55 | chain | host | `room u32`, generation headers |
| 56 | readers get | device | `room u32`, `after u32`, `limit u16` |
| 57 | readers | host | `room u32`, `version u64`, `next u32`, a roster body of readers (host flag: the host's own member) |
| 58 | readers changed | host | `room u32`, `version u64`, added (a roster body), removed ids |

Types 46 and 47 (search on the host) are retired.

### Type 1 — text

```
text_len        u32
text            text_len bytes, UTF-8
```

A message id is not sent with text. Every device derives it the same way,
from the sender leaf, the timestamp, the node, and the text
(`bots::legacy_message_id`). A reaction (type 16, sub-type 5) names that id.
The reaction carries a short token: the Unicode emoji, or `:name:` for one of
FreeSpeak's own emoji.

Emoji in text are ordinary Unicode characters where Unicode has one, so any
client or bot reads them. FreeSpeak's own emoji and the built-in stickers
are sent as `:name:` inside the text. A client that does not know the name
shows the `:name:` as written.

### Type 17 — sticker

```
room_id         u32
source_len      u32   (at most 8192)
source          source_len bytes, UTF-8 `.fsa` art holding exactly one sticker
```

This carries a sticker from a member's own folder. The art is text in the
format described in [emoji.md](emoji.md), so no image decoder runs on it.
The sender, the host and every receiver parse it with the same bounds, and
a sticker that does not parse is dropped: the host does not pass it on and
a client does not show it. The host also requires the send and view
permissions for the node. A v0.2.0 host does not forward type 17 and a
v0.2.0 client ignores it.

### Type 2 — file attachment

Attachments are capped at 5 MiB of plaintext. The file name is a single path
segment (no `/`, `\`, or NUL).

```
name_len        u32
name            name_len bytes, UTF-8
bytes_len       u32
bytes           bytes_len bytes
```

Optional virus scanning happens on the recipient, after decryption and before
the file is opened or saved. See [scanning.md](scanning.md).

### Type 3 — custom avatar (PNG)

Built-in default avatars are generated locally from the member's signature-key
fingerprint and are not sent on the wire. A custom avatar is a re-encoded PNG
(circle-cropped, 128×128, metadata stripped) of at most 128 KiB.

```
png_len         u32
png             png_len bytes
```

### Type 4 — display name

Display names are 1 to 64 UTF-8 bytes with no control characters. A default
name is generated locally (`Adjective Noun`, for example `Sleepy Walrus` or
`Turbo Pickle`) from bundled family-friendly word lists and a CSPRNG — never
from a hostname, username, or other device identifier. If that base name is
already used in the group, a short number is appended (`Sleepy Walrus 2`).
The user can reroll the generated name or replace it with one they choose.
Updates are distributed only as this E2E payload.

```
name_len        u32
name            name_len bytes, UTF-8
```

## Invites

An invite token is the UTF-8 string `freespeak-invite:` followed by standard
base64 (RFC 4648, with padding) of:

```
"FSINV1"            6 bytes
version             u8, 1
invite_id           16 bytes
host_public_key_len u16
host_public_key
advertise_len       u16
advertise           UTF-8 "host:port"
issued_at           u64 unix seconds
expires_at          u64 unix seconds
max_uses            u32
signature_len       u16
signature           Ed25519 over the fields above, under the host key
```

The host keeps a ledger of issued invites (uses, revoked, expiry) and consumes
one use only after the signature, expiry, revocation, and remaining-use checks
succeed.

## Voice payload and SFrame

Voice runs at 48 kHz mono, 20 ms frames (960 samples), compressed with
libopus. The wire payload is:

```
send_unix_ms     u64 BE
sframe           kid u32 BE || ctr u64 BE || AES-128-GCM(opus packet)+tag
```

SFrame keys are 16 random bytes made by each speaker, sealed with HPKE
(X25519, HKDF-SHA256, ChaCha20-Poly1305) to each person in its voice node
and sent in [signed voice-key messages](../crates/freespeak-proto/src/voice_keys.rs).
A speaker makes a new key whenever someone leaves the node, so the one who
left cannot open later voice frames. The host holds a key only if it sits in
the node. Devices check voice-key signatures against the device key they
pinned for the sender's member id, so the host cannot pose as a member.

`kid` is the sender's member id. The SFrame nonce is a 12-byte left-padded
counter. AAD is `kid || ctr` followed by the frame's epoch (0), sequence and
send time. A shared group media key is not used (RFC 9605 §7.2).

The host forwards voice ciphertext without keys and without mixing. Each
receiver runs a jitter buffer, decodes Opus, mixes locally, and applies
per-speaker volume. Readers skip a voice frame whose `send_unix_ms` is more
than 150 ms older than the local clock.

## On-disk logs (not on the wire)

Log file: magic `FSLOG` `0x01` `0x00` `0x00`, then records

```
payload_len u32
crc32       u32   # CRC-32 of (type || payload), ISO 3309 / ZIP polynomial
type        u16
payload     payload_len bytes
```

MLS state file (protocol 1 only; deleted once a space runs on protocol 2):
magic `FSMLS` `0x01` `0x00` `0x00`, a count of key/value pairs from OpenMLS
`MemoryStorage`, then a CRC-32. Written via temp + fsync + rename.


## Application payload types (FSCH)

| Type | Name | Notes |
| --- | --- | --- |
| 1 | text | UTF-8 chat |
| 2 | file | Legacy single-message file (must fit in one wire payload) |
| 3 | avatar | Re-encoded PNG |
| 4 | display name | |
| 5 | transfer manifest | Id, name, size, chunk plan, SHA-256, flags |
| 6 | transfer chunk | Per-chunk AES-128-GCM under the manifest's random key (protocol 1: then MLS) |
| 7 | transfer control | Ack, request, pause, resume, cancel, complete |
| 8 | link preview | Sender-fetched title only; receivers do not fetch |
| 9 | host policy | Host settings, taken only from the host (protocol 1: MLS-authenticated) |
| 10 | game index | Versioned game pack listing |
| 16 | bot and rich messages | Cards, callbacks, edits, and reactions (sub-type 5). Members use the reaction sub-type too. |
| 17 | sticker | A sticker that is not built in, sent as its `.fsa` art source (see below) |
| 18 | screen share control | Start, stop, and keyframe request for a screen share (see Screen share) |

There is no protocol-wide attachment size cap. A host policy (default 100 MiB,
0 = unlimited) bounds transfers.

In a text node with history the host keeps a file's sealed message and its sealed
pieces as they were relayed. A history page (type `history`) carries the message of each
file it has whole, and a `request` (type 7) from a member who may read the node back is
answered by the host itself, to that member alone, with the pieces from `index` on, in
frames that name the file's sender. Any other `request` goes to the sender as before. An
older device ignores files in history, and an older host keeps none. `MAX_PAYLOAD` on the wire is unchanged (8 MiB).

## Screen share

A share has a control part and a media part.

Control messages are application payloads of type 18, so the host checks them like chat. The first byte of the body is the kind:

| Kind | Name | Body |
| --- | --- | --- |
| 1 | start | `stream_id` (8), target kind `u8` (0 node, 1 member), target leaf `u32`, codec `u8` (1 H.264, 2 AV1), width `u16`, height `u16`, frames per second `u8`, then optionally features `u8` (bit 0: the share carries sound) |
| 2 | stop | `stream_id` (8) |
| 3 | keyframe request | sharer leaf `u32`, `stream_id` (8) |

The host allows a start only when sharing is enabled for the hub and the sharer is in a voice node, not muted, and allowed to speak there. A share to a member must name a current member. A keyframe request is passed on only from someone the share is for. Bots cannot share.

A sharer sends its start again, unchanged (the same `stream_id`), when someone new comes into its voice node while it shares to the node, so a member who joined after the share started is told about it. A device that already knows the stream keeps it and its key; versions before this one take it as a new start of the same stream and start showing it again from the next stand-alone picture. No new message or field.

The features byte is sent only when a feature is on, so a start without sound is the same 20 bytes as before. A reader ignores feature bits it does not know and anything after the features byte, so a later version can add to a start. Versions before the features byte refuse a start longer than 20 bytes; they do not see a share with sound.

Media travels on channel `0x05`, over TCP only. Each frame payload is one part of one encoded video frame, or one packet of the share's sound:

```
stream_id       8 bytes
frame_no        u32   (for sound: the sound packet number)
part            u16
parts           u16   (1 to 88; 1 for sound)
flags           u8    (bit 0: keyframe, bit 1: sound, bit 2: paused)
sealed          up to 48 KiB of the frame (1500 bytes of sound), AES-128-GCM, 16-byte tag
```

- Key: a random 16-byte key per share, which the sharer seals to each person the share is for (see `voice_keys.rs`). Nobody else holds it, the host included unless the share is for the host.
- Nonce (12 bytes): a domain byte (0 for picture parts, 1 for sound parts), three zero bytes, `frame_no`, `part`, two zero bytes. Pictures and sound count on their own, and the domain byte keeps the two counters apart, so no nonce repeats under a key. A stream never reuses a frame or sound packet number.
- Bound into the tag: the frame's epoch and the whole header above, flags included, so a part cannot be turned from sound into picture or back.
- Sound: one 20 ms Opus packet (48 kHz, one channel, 96 kbit/s) in one part, sent only on a share whose start said it carries sound. The host drops sound parts of any other share; a viewer drops them too.
- Paused: the picture is the last one again because the shared window is minimized. Viewers that do not know the bit ignore it.

An encoded frame is at most 4 MiB. The host relays a part only for a stream its sender announced, in the current epoch, within that sharer's byte budget (the hub's `screen_max_kbps`, 12,000 by default, with a two-second burst), and only to the people the share is for: members in the sharer's voice node, or the one member named. The host cannot read the parts. Nothing is stored.

A frame of an H.264 stream is one access unit as an Annex B byte stream (start codes, with the parameter sets in front of every stand-alone picture). The sharer sends a stand-alone picture first, every three seconds, and when a viewer asks. A viewer that sees a gap in `frame_no` drops frames until the next stand-alone picture and asks for one, at most once a second. How a share is captured and shown is in [screen-share.md](screen-share.md).

A share to one member is kept from the others by the host's routing. The key comes from the group, so it is not a secret from other members who obtained the ciphertext some other way.
