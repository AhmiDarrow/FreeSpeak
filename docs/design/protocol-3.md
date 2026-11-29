# Protocol 3: end-to-end chat and files

Status: design, November 2026. Builds on [protocol-2.md](protocol-2.md) and on round 3 (key pinning with `KeyPins` in `members.rs`, and the safety number over member ids and device keys). Line numbers are not given on purpose: other branches are moving the same files.

## Why

In protocol 2, chat (text, edits, deletes, reactions, replies, cards, stickers, link previews), files, names and avatars travel as `FSCH` plaintext inside the device-to-host channel (`channel.rs`). The host reads all of it and could change it, and the file key travels in the manifest (`transfer.rs`). Voice and screen shares already avoid this (`voice_keys.rs`, `sframe.rs`). Protocol 3 does the same for chat and files, and signs names and avatars.

## Owner's decisions

- **Host reads**: a host run from the desktop app is a reader of every room, and every member is shown this. A headless `freespeak-server` holds no room key and reads nothing.
- **Names and avatars**: signed by the member's device, not encrypted. The host can read them but cannot forge or change them.
- **Plaintext history from protocol 2**: erased from the host when it upgrades to protocol 3. **This cannot be undone.** The release notes and the host's upgrade prompt must say so before it happens.
- **Mention badges stay.** The host sees which member ids a message mentions and nothing else of it.
- **Bots** (external and host bots) read a room only where that room is opened to them, which members can see, and then forward-only (section 2).
- **No cap on readers.** Slow key rotations in huge rooms are accepted.

## 1. What the host sees and can do

### Readers
A room's readers are the members who may VIEW it (from roles, overrides and guests, as today), plus:
- **the host member**, when the host runs from the desktop app;
- **any bot the room is opened to.**

The host member of a headless server is never a reader. Every client shows a room's reader list, with "The host reads this room" or "Bot X reads this room" where that applies.

### The host can see (metadata)
- Who is connected, from where, and when. Who is online. Voice seating. All as today.
- For each message: the author's id, the room, the host's time and the sender's signed time, the length padded to buckets, the kind (post, edit, delete, reaction, file, callback), the target id of an edit, delete or reaction, and the ids of the members it mentions (plus an "everyone" flag).
- Files: transfer id, total size, chunk count, and the flags image / GIF / inline / game / theme.
- Names and avatars (signed, so it cannot change them).
- Everything the host writes itself: rooms and their names, roles, policy, Home, bot settings and slash-command lists, game packs and themes.

### The host cannot
- Read a room it is not a reader of: no text, no files, no file names.
- Forge or change any member's message, edit, delete, reaction, card, file, name or avatar. Pin a message on someone else. Move a message to another room or hub. Play an old message as a new one.
- Give a removed member what other members send after the next key rotation, unless it hides the removal from every member (that member then still shows as a reader to everyone), or hides it from one member and also withholds that member's key messages from the rest (see below).

Hiding a removal from only some members is weaker than it looks:
- A member who still sees the removed one as a reader treats them as a newcomer. What that member sends goes to whoever it sees as a reader, as it always does.
- That member never hands on a key of the current generation itself to someone outside the key's signed recipient lists. In a history-off room the newcomer gets a step. In a history-on room the member makes a new generation, sealed to everyone. Every other device takes a key only after its signed recipient list checks against its own readers. A recipient it does not see as a reader is flagged, and it makes a new generation without them.
- What is left, in a history-on room: that new generation's link opens the history before it, as for any newcomer. If the host also withholds that generation from the other members, they keep sending under the old one, and the removed member reads it through the link until they get the new key. Their devices show "waiting for a key" for the messages sent under it.

### The host can still
- Drop, delay or reorder messages. Withhold keys: the device shows "waiting for a key" and asks other readers.
- Admit a member it controls, or give someone VIEW. This shows up in reader lists, as a "new reader" line in small rooms, and as a warning when a key's recipient list includes someone a device does not see as a reader.
- Tell members different things about who the readers are. Signed recipient lists make this partly detectable.
- Delete stored messages without a trace. That is the same as never relaying them.

### A desktop host owner reads every room
On a desktop-hosted hub, that owner reads every room as a member. What protocol 3 adds there is **integrity**: the host cannot forge or change messages. It adds no secrecy from that owner. A headless server gets both secrecy and integrity.

### Removed members (from a room or the hub)
- They keep what is on their device.
- With the host's help, they can open stored ciphertext for every key they held. With history on, that is the history up to their removal. With history off, it is everything from when they joined until the rotation that follows their removal.
- Nothing sent after that rotation opens for them.

## 2. Keys

### Device keys
- **Signing key**: the Ed25519 device key pinned by `KeyPins` (round 3). Every check below is against the **pinned** key. A roster entry that `KeyPins::check` refuses is never sealed to, and is shown as "X's key changed".
- **Box key (new)**: an X25519 key per device per hub, kept on disk.
  - `seal.rs` `BoxKey` gains `to_bytes` / `from_bytes`. The key file is owner-only and included in `backup.rs` backups.
  - It is announced in a signed `BoxKey` message: `"freespeak-boxkey-v3" || space_id || member_id || box_public || created`.
  - The host stores it and serves it with roster and reader entries. A receiver accepts it only when the signature verifies against the pinned key.
  - It is renewed every 30 days. An old private key is kept until its mailbox is drained.
  - The safety number is extended to cover `(id, device key, box key)`.
- **Voice keys stay as they are.** The ephemeral voice `BoxKey` in `voice_keys.rs` is for people who are online; room keys must reach people who are offline.

### One key per room per generation, not per sender
Voice keys are per speaker because voice rooms are small and live. For chat, per-sender keys would cost (senders × readers) seals after every removal. One key per room costs one set of N seals per removal, done by one device. The patterns from `voice_keys.rs` are kept: random keys, one HPKE copy per holder, a "given" set, renewing when a former holder is no longer meant to have the key, skipping a key that cannot be sealed to, asking again, and rate-limited answers.

### Key structure for room R
- A generation `g` has a random 32-byte root `R_g`.
- **Lanes**: `L_{g,1} = HKDF(R_g, "freespeak-lane-v3")`, and `L_{g,s+1} = HKDF(L_{g,s}, "freespeak-step-v3")`. The chain only goes forward. Messages are always sealed under a lane with `s ≥ 1`. Roots are used only for the history chain.
- **Key ids**: `key_id = SHA-256("freespeak-room-key-id" || key)[..16]`. The id commits to the key. Concurrent rotations simply give two valid ids.
- **Message key**: `mk = HKDF-SHA256(salt = key_id, ikm = L, info = "freespeak-msg-v3" || sender_id || msg_id)`, used with ChaCha20-Poly1305 and a zero nonce. It is unique per message, so many senders can share one lane with no nonce risk. A repeated `(sender, msg_id)` is dropped.

### When keys change
- **New generation** when anyone this device has seen as a reader while the current key was current is no longer a reader (kick, ban, leave, losing VIEW, guest removed, a bot's access closed). Also after 7 days or 100k messages.
  - The trigger is the device's own record of who was a reader, not the seal records, so a host that hides a seal record cannot suppress a rotation.
  - **Lazy (the correctness rule)**: a device rotates before it sends, if needed.
  - **Proactive (the speed rule)**: an online reader with PERM_MANAGE_MESSAGES in the room rotates after a random 0 to 10 seconds, and stands down if a new key arrives first.
- **New step (one seal, to the newcomer only)** when a reader is added to a history-off room, or when the reader added is a bot. Everyone else hashes forward.
- **New generation** when an ordinary reader is added to a history-on room. A copy of the current root would reach the newcomer alone, so the other senders would never learn that the key's holders grew.
- **Before sending under a key this device did not make**, its signed recipient list must check. Either the hash equals the hash of this device's readers, or the ids given with the copies, plus what it checked before, give the hash. Otherwise the device makes a new generation first. The list is checked for every signed header of the current generation, including those with no copy for this device.
- A lane or root is sealed again only to a member in one of its signed recipient lists, or, for a key this device made, to a reader it saw when it made the key. Copy ids are not signed, so they never count. Everyone else gets a step.

### Who gets what
Every client enforces this itself, from the roster's bot and host flags:
- Ordinary readers in a history-on room get `R_g` and the lanes.
- **Forward-only readers** get lanes only. Forward-only readers are: every newcomer in a history-off room, and every bot.
- The desktop host member is an ordinary reader of every room.

### `RoomKey` message (new app type)
- **Signed header**: `room, key_id, kind (1 generation | 2 step | 3 copy of an existing key), parent key_id, created, reason, recipients_count, recipients_hash (SHA-256 of the sorted ids), link`.
  - `link` is filled only in history-on rooms: `AEAD(HKDF(R_g, "freespeak-link-v3"), aad = key_id || parent, R_{g-1})`. A generation has one parent: a chain header naming another than its signed header did, or two headers naming different ones, are refused.
  - `created` is the generation's time. A later header for a lane already held does not change it, and a step takes its parent's.
  - Signature: `"freespeak-roomkey-v3" || space_id || giver || header`.
- **Copies**: `seal_to(box_pub(m), "freespeak-room-key-v3", aad = space_id || room || key_id || giver || m, key)`, at most 1024 per message, paged. A copy needs no signature of its own: it must open to a key that matches the signed `key_id`.
- **A key is accepted only if** the header verifies against the giver's pinned key, the giver is a current reader, and the opened key matches `key_id`. A recipient key that cannot be sealed to is skipped, as in `voice_keys.rs`.
- **Mailbox**: the host keeps each header plus each copy, indexed by recipient. At sign-in a device sends `KeysGet {since}` and gets its own copies with their signed headers. Offline devices catch up without the giver being online.
- **Key needed**: the host tells a few online readers `KeyNeeded {room, members[]}` for readers who have no current key. Any reader may answer with kind-3 copies, after checking against its own view that the member is a reader. Answers are rate-limited per asker, as voice does.
- **Key ask**: a device holding a message it cannot open sends `KeyAsk {room, key_id}`, again after 2 seconds, then waiting twice as long each time (at most 32 seconds), for up to 5 minutes. It keeps at most 256 missing keys, and drops the oldest when full. A key is noted as missing only after the message passes the signature and repeat checks.
- **Recipient lists**: the full list behind `recipients_hash` is served on request. Clients check it automatically in rooms with up to 2000 readers, and on demand in larger ones. A recipient the client does not see as a reader triggers a warning.

### Readers list (host-authored)
Large hubs send only part of the roster, so clients cannot list a room's readers themselves. The host provides:
- `ReadersGet {room, after, limit}` → `Readers {room, version, entries[(id, ed25519, box_pub, box_sig, flags host|bot)], next}`.
- `ReadersChanged {room, version, added[], removed[]}`.

Clients run each entry through `KeyPins`, check the box key signatures, and compare with their RoleState where they can. A member the host leaves out is denied service and can recover with `KeyAsk`.

### Signatures, replay and order
- Every sealed message is signed with Ed25519, and the signature covers `space_id`, the author id and the room. This stops forgery by the host (which, on the desktop, is a reader) and by one reader posing as another.
- A repeated `(sender, msg_id)` is dropped.
- A message is named by `(author, msg_id)`, not by `msg_id` alone. The header carries the signed `target_author` of an edit, delete or reaction, so a member who uses another's `msg_id` first takes nothing over.
- A live message from a member this device does not see as a reader is refused.
- Edits apply in the order of the signed `sender_seq` (per sender, per room, rising, kept on disk), and an older edit played back is ignored.
- Messages are displayed in the host's order, with the signed time shown.
- Trade-off: signed messages can be proven to third parties. There is no deniability.

## 3. Wire format

### Sealed envelope, app type 48 (`APP_SEALED`)
```
"FSCH" 48 ts_ms u64          sender's clock (signed)
room        u32
kind        u8    1 post | 2 edit | 3 delete | 4 reaction | 5 file | 6 callback (sealed to one member)
msg_id      [16]  random
target      [16]  edit/delete/reaction: the message it changes; else zero
target_author u32 who wrote target; else zero
sender_seq  u64
key_id      [16]  zero for kind 6
mentions    u16 n, n x u32; flags u8 (bit 0 everyone; any other value is refused)
file_hint   kind 5 only: transfer_id[16] total_len u64 chunk_size u32 chunk_count u32 flags u32
sealed      bytes  ChaCha20-Poly1305(mk, nonce 0, aad = space_id||sender_id||all fields above)
                   over the padded inner payload
signature   bytes  Ed25519 over "freespeak-sealed-v3"||space_id||sender_id||all fields above incl. sealed
```
- **The inner payload is today's FSCH payload, encoded and decoded by today's code**: text (1), file (2), manifest (5), link preview (8), bot (16: Rich, Edit, Reaction, Callback), sticker (17).
  - A receiver requires the inner room to equal the outer room, the inner type to fit the kind, and the inner time to be close to the outer time.
  - Padding: a length prefix, then up to the next multiple of 256 bytes until 4 KiB, then the next multiple of 4 KiB.
- **Message ids**: text now carries the random `msg_id`. `bots::legacy_message_id` is no longer used for new messages.
- **Callbacks** to a member's or external bot's card: kind 6, sealed with HPKE to the card author's box key. Callbacks to a host bot's card stay plaintext, because they go to the host anyway.
- **Delete**: the sealed part may be empty. The signer must be the author or hold PERM_MANAGE_MESSAGES.
- **Unchanged and plaintext**: transfer control, `Commands`, `Suggestions`, `Presence`, and every host-authored type.
- **Display name (4) and avatar (3)** gain a signature, `"freespeak-profile-v3" || space_id || sender_id || body`, checked by the host and by every device. The roster pseudonym from join becomes the generated default only. The name a user chooses travels as this signed name.

### New app types
`APP_BOX_KEY`, `APP_ROOM_KEY`, `APP_KEYS_GET`, `APP_KEY_ASK`, `APP_KEY_NEEDED`, `APP_CHAIN_GET`, `APP_CHAIN`, `APP_READERS_GET`, `APP_READERS`, `APP_READERS_CHANGED`. They are numbered after the last protocol-2 type in `protocol.rs`. `APP_SEARCH` and `APP_SEARCH_RESULT` are retired.

### Version and greeting
- `PROTOCOL = 3`.
- A protocol-2 device does **not** refuse a protocol-3 host (its check is `protocol < PROTOCOL`, and 3 < 2 is false). So `JoinRequest2` and `Auth2` gain a trailing protocol byte (a missing byte means 2), and a protocol-3 host refuses anything below 3 with `NEEDS_NEWER_APP`. The byte does not need a signature: the channel is already open before join and auth.
- A protocol-3 device refuses a host below 3 with `HOST_NEEDS_UPDATE`, as protocol 2 did, and remembers that a hub once ran 3, so it refuses that hub if it later answers with 2.
- There is no mixed mode. DMs (`friend.rs`) take the same path: they gain signatures, and their host is the other person.
- Host policy gains `host_reads` (1 for the desktop app, 0 for `freespeak-server`). Clients show it.

### What the host does with a sealed message
It reads only the header. It uses it for:
- `app_allowed`: VIEW and SEND, bot scopes, mass mentions from bots (the `everyone` flag), and authorship of edits and deletes (`rich_authors` keyed by `(author, msg_id)`, checked against `target_author`);
- `route_of`, slow mode (`kind == post`), rate limits, the ciphertext size cap (32 KiB plus overhead), storage, unread counts with the mention flag (from the header ids, in place of `mentions_member`), and retention.

What moves to the receivers:
- the sticker parse bounds;
- card, row and text limits on edits;
- "a bot may not offer a program";
- whether the mention flags match the text: receivers raise a mention only when the flag says so and the text agrees, and ignore "everyone" from a bot without the scope.

### Upgrade
1. **The host erases all plaintext chat history when it first starts on protocol 3.** That means every room's chat-store segments, the in-memory search index, and `room_changes`.
   - **This cannot be undone.** The desktop app asks for confirmation first, and says the old messages will be gone from the host for good, while copies already on members' devices stay there. `freespeak-server` needs `--erase-old-history` (or the same line in its settings) before it will start on protocol 3.
   - The release notes carry the same warning.
   - Devices keep their local copies (the `REC_CHAT` log). They show them marked "from before end-to-end encryption", and never send them back to the host.
2. Every device announces its box key at sign-in. The first sender in each room makes generation 1. A member who has not been back since the upgrade gets the key through `KeyNeeded` when they return.

## 4. History
- The host stores sealed envelopes as received, with its own sequence number, time and author. `HistoryItem.payload` is the envelope.
- **Deletes** remain metadata: the host drops the target and can delete the stored record. **Edits** can no longer be merged by the host: `as_now` sends the original plus the newest edit, and the client merges them after checking the edit was signed by the original author.
- A device checks each signature against the pinned key and opens each message with the key named by `key_id`. If it lacks the key:
  - **history on**: it sends `ChainGet {room, from key_id}`, then unwraps back from the root it holds, checking every `key_id` on the way;
  - otherwise: `KeyAsk`.
- **History on**: an ordinary newcomer receives the current root and can read back through the chain within retention. That matches today, where the host serves full history to anyone who may view. Turning history on starts a new generation with **no link back**, so what was said before stays closed. Until then no root of the generation before is given out. The device decides this from the order of events, never from a time the host gives.
- **History off**: newcomers are forward-only, and the host stores nothing, as today.
- **Bots** are always forward-only.
- **Removed members** cannot go forward through the chain: each link wraps the older root under the newer one.
- **On the device**: the newest root and lane per room, plus a cache of keys, sealed at rest with the `vault.rs` key. A device restored from backup (identity plus box key) drains its mailbox and walks the chain again.

## 5. Search
- Search on the host is removed. A searchable index on the host (keyed word tokens) was rejected: it would show the host which messages share words, and frequency analysis on chat recovers a lot.
- **New device-side store**: the `freespeak-store` `ChatStore` and `SearchIndex`, run on the device, holding decrypted inner payloads per hub and room, each record sealed with the vault key.
- **Find messages** (`views/find.rs`, `stage.rs`): search what the device holds as you type, plus "Search older messages too" in history-on rooms. That fetches pages back through retention (up to 64 MiB per room, like `BUILD_BYTES`), opens them, indexes them, and shows progress.
- **What gets worse**:
  - The first full search on a new device is slow and costs bandwidth and storage, which matters on phones.
  - A device finds only what it can open, so forward-only readers cannot search the past.

## 6. Bots and the checks the host used to make
| Feature | Protocol 2 | Protocol 3 |
|---|---|---|
| External bots | members that read where their role views | read only rooms opened to them (a room setting, shown to members), forward-only |
| Host bots: output | plaintext | plaintext, signed by the bot's device key, kind post. Their content comes from the host anyway, so they need no key to post. |
| Host bots: input | every message | `Event::Message.text: Option<String>`, filled only in rooms opened to that bot. On a headless server, opening a room to a host bot makes the server a reader of it, and members are shown that. |
| Rules that need text (`word_filter`, `!commands`, `Cond::Contains` / `Matches`, Lua text) | work | work only in opened rooms. `Engine::validate` warns when the rule is set up. |
| Rules that need no text (welcome, auto_role, levels counting messages, announcements, feed, server_status, tickets, giveaways, buttons on their own cards, join / leave / voice) | work | unchanged |
| Reactions on a host bot's card | the emoji is visible | the emoji is sealed. Buttons are unchanged. |
| Slow mode, rate limits, size limit | host | host, from the header |
| Mention badges and notifications | host parses the text | ids in the header (owner's decision). Notifications for rooms being watched come from the opened text. |
| Link safety | client | unchanged |
| Deleting by a moderator | host | host checks the permission; the delete is signed; receivers check the signer |
| Word filter, sticker bounds, card limits on edits, no programs from bots | host | receivers. The host can still mute, kick and ban. |

## 7. Files
- **Keep the random per-file key** (`Manifest.key`). Do not derive it from the room key.
- The whole `Manifest` (name, MIME type, SHA-256, key, room) is the sealed inner payload of a kind-5 envelope. Only `file_hint` is outside, for `route_of`, the relay byte budget and the 32-per-member limit.
- Chunks are unchanged: AES-128-GCM with AAD = id || index. The host relays chunks it cannot read, by the visible transfer id and owner.
- Receivers check that the inner manifest matches the hint, and the SHA-256 at the end.
- The host's `TransferManager` gets keys only where the host is a reader.
- The name checks `file_allowed` made move to receivers: direction marks, program types, and "no programs from bots".
- Single-message files (type 2) and GIFs are sealed like any message.
- **Game packs and themes** are published to the whole hub and served by the host. They **stay readable by the host by design**, and are signed by the publisher (the host key, or the member's device key for member uploads).

## 8. Names and avatars
Signed and not encrypted, as the owner decided. The host and the devices check the signature against the pinned key. The host keeps its name book only for its own window and its bots. `KeyPins` already stops the host from swapping a member's key, so the host can no longer rename someone or change their avatar.

## 9. Cost
- **HPKE seal**: about 100 µs, about 90 bytes per copy.

| Readers | One rotation, one core | Upload and mailbox |
|---|---|---|
| 100 | 10 ms | 9 KB |
| 1k | 0.1 s | 90 KB |
| 10k | 1 s | 0.9 MB |
| 50k | 5 s (phone: 15 to 30 s) | 4.5 MB |

- A rotation happens once per removal burst and once a week, not per sender. Seals are spread over threads.
- **No reader cap** (owner's decision). The proactive moderator rotation keeps most senders from waiting.
- Joins to a history-off room, and bots joining, cost one seal each, plus a hash per reader for a step. An ordinary newcomer to a history-on room costs a new generation, made lazily, so joins between two sends share one.
- A device whose key's recipient list does not check (a host stripping copy ids, or reader views that differ) makes a new generation before it sends.
- **Per message**: Ed25519 signing (about 20 µs) and verification (about 50 µs, so about 5 ms per 100-message history page), and about 140 bytes of overhead plus padding.
- If huge rooms that are both end-to-end and quick to rotate are ever needed, the next step is TreeKEM-style O(log N) updates. Not planned.
- These figures are estimates. Measure them with `freespeak-server loadtest`.

## 10. Phases

### Phase 1: box keys and signed names and avatars
Additive message types. They can ship before the cutover if host and devices update together.
- **Files**: `seal.rs` (persist `BoxKey`), `members.rs` (roster entry gains box key and signature; extend the safety number), `identity.rs` (safety number input), `protocol.rs` (`APP_BOX_KEY`, signed types 3 and 4), `client.rs`, `host.rs` (`dispatch_app` for names and avatars, store box keys), `backup.rs`.
- **Tests**:
  - a box key is refused when its signature is bad, when it is signed for another hub or another member id, or when it is signed by anything but the pinned key;
  - a name or avatar the host changed, or replayed from another member, is refused;
  - a roster entry `KeyPins` refuses is never sealed to, and its member shows as "key changed";
  - the safety number changes when a box key changes.

### Phase 2: `room_keys.rs` and `sealed.rs` in `freespeak-proto`
Pure code with unit tests and no wire use, so it can merge on its own. It covers generations, lanes, steps, `key_id`, the history chain, copies, `RoomKey`, the reader-history trigger, forward-only rules, ask-again and rate limits, the envelope, padding and message keys.

**Tests** use a `settle()` harness like `voice_keys::tests`, with a **hostile relay closure** that can drop, replay, reorder, re-attribute, swap or inject messages:
- **who can open what**:
  - only readers can open; the host member of a headless host cannot;
  - a removed reader cannot open the first message after their removal, even when handed it;
  - a newcomer to a history-off room cannot open ciphertext from before they joined, even when the relay hands it over;
  - a newcomer to a history-on room walks the chain; a removed member cannot go forward;
  - a bot cannot open anything from before it became a reader;
- **forgery and replay**:
  - forgery fails for any change to room, kind, target, mentions, `key_id` or ciphertext, for re-attribution to another member, and for replay from another hub;
  - a `RoomKey` from someone who is not a reader is refused;
  - a copy that opens to a key that does not match `key_id` is refused;
  - a repeated `(sender, msg_id)` is dropped;
  - an edit from anyone but the author, and an old edit played back, are ignored;
  - a delete with no signature, or signed without the permission, is ignored;
- **key delivery**:
  - a withheld key is asked for again;
  - a recipient list with someone who is not a reader is flagged;
  - two concurrent rotations both open;
  - one bad box key does not stop a rotation;
- **parsing**: hostile lengths and counts are refused.

### Phase 3: protocol 3 for chat (the cutover; ships with phase 4)
- **Files**:
  - `protocol.rs`: `PROTOCOL = 3`, the new types, the device's protocol byte, `host_reads`;
  - `host.rs`: `app_allowed`, `route_of`, `slow_mode_allows`, `store_message`, `unread_kind`, `rich_authors`, `as_now`, `answer_history`, the mailbox, the readers list, the host's own key ring (desktop only); erasing history at upgrade; removing `answer_search`, `own_search`, `search_store` and `searchable`;
  - `host_settings.rs`: `host_reads`, which bots each room is opened to;
  - `client.rs`: seal on send; verify and open live and in history; the key ring; draining the mailbox at sign-in; the device-side `ChatStore`;
  - `space.rs`, `bots.rs`, `freespeak-hostbots` `lib.rs` (`text: Option`) and its rule validation;
  - `freespeak-server` (the `--erase-old-history` flag);
  - UI `model.rs` (`apply_space`, `poll_session`): reader lists and badges, "waiting for a key", key-change warnings, the confirmation before erasing;
  - `wire-format.md`, and "Limits by design" in `security-review.md` (replace "The host reads every node");
  - `crypto_info.rs`: replace "What the host can read" and "File transfer keys".
- **Tests**: update `tests/history.rs`, `search.rs`, `edit_delete_reply.rs`, `profiles.rs`, `protocol2.rs`, `permissions_bots.rs`, `host_bots.rs`, `tickets.rs` and `watch.rs`. Add `tests/e2e_chat.rs`:
  - a headless host's data folder holds none of the sent text (read every chat-store file), and its chat queue gets nothing;
  - a desktop host reads every room, and every member's reader list shows it;
  - upgrading erases the old history from the host and keeps devices' local copies; the server will not start without the erase flag;
  - a protocol-2 device is refused with the "newer FreeSpeak" text; a protocol-3 device refuses a protocol-2 host, and refuses a hub that once ran 3 if it later answers with 2;
  - a removed member's own client cannot open later messages when handed them;
  - an offline member reads on return from the mailbox alone, with the sender offline;
  - mention badges still work, and the host sees only the ids.
- **Hostile host hook**: a frame-tamper hook compiled only under `cfg(any(debug_assertions, feature = "ci-hooks"))`, like the existing test switches. It can flip bytes, re-attribute, replay, move a message to another room, drop `RoomKey` messages and swap roster keys. Clients must show nothing forged, warn on key swaps (through `KeyPins`), and recover withheld keys from a reader through `KeyAsk`. An attacker on the network path is tested with the impostor and relay pattern in `tests/greeting.rs`.

### Phase 4: files (same release as phase 3)
- **Files**: `transfer.rs` (the hint and the sealed manifest), `host.rs` (`route_of` and `file_allowed` from the hint), `space.rs`, `client.rs`, name checks in the UI.
- **Tests**:
  - a headless host cannot read a file name or contents (scan its transfers folder);
  - a swapped or truncated chunk fails;
  - a hint that does not match the inner manifest is refused;
  - a bot's program is refused by the receivers.

### Phase 5: search on the device
Implemented in protocol 3. Find searches messages this device has opened, including older pages it fetches from the hub. Each room's local search records are sealed on disk.
- **Files**: `views/find.rs`, `stage.rs`, the device-side `freespeak-store` `SearchIndex`.
- **Tests**: search finds opened history after fetching it; it finds nothing the device cannot open; no query text reaches the host.

### Phase 6: extras (each independent)
Slash commands aimed at a bot sealed to that bot alone, reports a moderator can verify (forwarded with the author's signature), a warning on `sender_seq` gaps, and box-key renewal every 30 days.

**Order**: phase 1 needs round 3 (`KeyPins`). Phase 2 stands alone. Phase 3 needs phases 1 and 2. Phase 4 ships with phase 3. Phase 5 needs phase 3.

## What gets worse
- Search on the host is gone, and the first full search on a device is slow.
- Bots lose message text unless a room is opened to them.
- The host no longer filters content; receivers drop what breaks the rules.
- A newcomer may wait for a reader to come online.
- After a kick, the first send in a huge room can take seconds.
- Phones pay CPU and battery.
- Signed messages can be proven to third parties.
- Each message is about 140 bytes larger, plus padding.
- Bots' history starts when they became readers.
- The old plaintext history on the host is lost for good.
- On a desktop-hosted hub, the owner still reads every room.
