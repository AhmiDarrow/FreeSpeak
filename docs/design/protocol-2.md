# Protocol 2

Status: being implemented (November 2026). Why: [large-spaces.md](large-spaces.md),
decisions 1, 5 and 7. This page is the wire contract; `wire-format.md` is
updated from it when protocol 2 ships.

## What changes

- **No space-wide MLS group.** Membership is the host's roster. Joining is
  admission plus a host-assigned member id; leaving is removal from the
  roster. Nobody processes a commit when someone joins or leaves.
- **Member ids** (`u32`) are assigned by the host, start at 1, and are never
  reused. They take the place of the MLS leaf everywhere on the wire: frame
  `sender`, occupancy, moderation targets, voice key holders, screen
  targets. The host is a member too, with its own id.
- **Application frames carry the payload in the clear inside the channel**
  (`CHANNEL_APPLICATION`, payload = the `FSCH` application plaintext, exactly
  as it was inside MLS). The channel encrypts and authenticates every frame
  between a device and the host (`channel.rs`).
  - Device to host: `sender` is the device's member id; the host checks it
    against the session.
  - Host to devices: the host re-sends the frame with `sender` set to the
    author's member id, `epoch` 0 and its own per-connection sequence.
- **The roster is host-authored state** like rooms and roles: application
  type 20 `Roster` (below). A full copy goes to a device when it signs in;
  changes go to everyone as they happen.
- **Voice key messages are signed** with the sender's device key (Ed25519).
  The signature alone does not stop the host, which relays them and also
  sends the roster, from forging them: it could give a member's id a key of
  its own and sign with that. What stops it is that devices pin keys (see
  "Key pinning" below). Sealed copies are unchanged (HPKE to each holder).
- **Voice and screen frames** carry `epoch` 0 always. A new key starts a new
  replay window, and a membership change anywhere no longer touches voice.
- **Transfers**: the manifest carries the chunk key (16 random bytes) chosen
  by the sender, in place of the MLS exporter.

## Greeting and version

`Hello` keeps control version 1, so every FreeSpeak since 0.1 can read it,
and gains a trailing byte: the **protocol** (absent: 1; this host: 2).

- A protocol-2 device that greets a protocol-1 host stops with "This host
  runs an older FreeSpeak. Ask them to update."
- A protocol-1 device sends `JoinRequest` (2) or `Auth` (5). A protocol-2
  host answers `JoinReject` / `AuthFail` with "This space needs a newer
  FreeSpeak. Update FreeSpeak to join."

## New control messages

Control version 1, new types:

| type | name | body |
|---|---|---|
| 9 | JoinRequest2 | `invite_raw` (sealed as before), `device_public_key`, `pseudonym`, `bot u8`, `signature` |
| 10 | JoinAccept2 | `space_id`, `your_id u32` |
| 11 | Auth2 | `device_public_key`, `signature` |
| 12 | AuthOk2 | `space_id`, `your_id u32` |

Signatures (Ed25519, device key):

```
join2: "freespeak-join-v2" || nonce || len(invite_raw) || invite_raw || pseudonym || bot
auth2: "freespeak-auth-v2" || nonce || host_public_key || space_id
```

`space_id` is 16+ bytes the host makes once; an existing space keeps its old
MLS group id as its space id, so saved sign-ins keep working.

After `AuthOk2` the host sends the full `Roster`, then rooms, roles and
policy, as before.

## Roster (application type 20, host only)

```
full          u8     1 = this is everything (replace), 0 = changes
count         u32
  id          u32
  public_key  bytes  Ed25519 device key
  pseudonym   bytes  UTF-8
  flags       u8     bit 0 bot, bit 1 host, bit 2 gone (removed: drop it)
```

## Signed voice key message (application type 19, changed)

The body is unchanged, followed by `signature` (bytes): Ed25519 by the
sender's device key over `"freespeak-voicekey-v2" || sender_id || body`.
Receivers drop a key message whose signature does not verify against the
sender's key in the roster, which is the pinned key (below).

## Key pinning

Ids are never reused, so an id's device key never changes. Each device keeps
the key it first saw for every member id of a space in that space's folder
(`key-pins.bin`, a roster body with no names), from every `Roster` and
`RosterPageResult` it takes from the host. An entry that gives a known id a
different key is refused: the pinned key is put back, so voice-key messages
and anything else checked against the roster still need the member's real
key, and the device shows "<name>'s device key changed: the host may be
tampering; voice from them is ignored". A removed id stays pinned.

The first sight is trusted as it comes: a host that lies from the start about
a member a device has never met is caught only by comparing safety numbers.
The safety number hashes every (id, key) pair the device knows, in id order,
and follows the roster as it changes; names are not in it, because they
change legitimately.

## Migration

- **Host**: `admitted.bin` becomes the roster. Active records keep their old
  leaf as their id; removed records that collide get fresh ids; the next id
  is one past the largest. The host adds itself if missing. The old MLS
  state files (`mls-state.bin`, `commits.bin`) are deleted when the host
  starts; backups leave them out.
- **Device**: it signs in with its device key and is told its id. Its old
  MLS state files are deleted at sign-in.
