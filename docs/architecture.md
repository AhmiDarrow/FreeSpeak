# FreeSpeak architecture (locked)

These decisions are locked and should not be quietly reversed later.
Security choices that are costly to retrofit are called out as such.

Changed on purpose, not quietly: [design/large-spaces.md](design/large-spaces.md)
(November 2026) moves hub text nodes from the hub-wide MLS group to the
encrypted host connection from protocol 2, keeps MLS for voice nodes, screen
shares, DMs and new sealed nodes, and replaces the flat chat log with a
per-node store. [design/home.md](design/home.md) adds the hub Home and
Lua custom widgets.

## Product contract

- 100% open source and untouchable: no vendor, platform, app store, cloud, or
  license holder can dictate what FreeSpeak may do or whether it keeps running.
- No central service, no accounts, no kill switch, no telemetry.
- Accountless: device keys are generated locally; nicknames are host-scoped
  pseudonyms, not identities. The visible display name defaults to an in-house
  adjective-plus-noun generator (rerollable until the user sets their own name)
  and is distributed as an MLS application payload, not taken from the OS.
  Default avatars are geometric identicons derived from the signature-key
  fingerprint; custom avatars are cropped, re-encoded, and sent the same E2E
  way. Optional attachment scanning uses a ClamAV *process* (never libclamav),
  is off by default, and never uploads a file or a hash.
- Invites are signed capability tokens (expiry, max uses, revocable). An invite
  never contains conversation or MLS keys. Admission (host access) is separate
  from MLS membership.
- On private hosts, only the admin/host device commits Adds and Removes. Other
  members may later Propose; they do not Commit in this step.
- Peers never see each other's IP addresses by default. Every message and every
  MLS handshake travels through the host, which forwards ciphertext it cannot
  decrypt unless the host admin is also a member of that conversation (in step 1
  the host process *is* the admin member, and that fact is visible).
- Updates, when they exist, are user-controlled. This step does not phone home.
- Distribution is a direct, signed download when we start signing. App stores,
  if ever used, are optional extras.

## License

- Code: AGPL-3.0-or-later. This does not restrict speech or anonymous use. It
  prevents a closed fork with accounts or a kill switch from becoming the easy
  official network.
- No project CLA. Inbound license equals outbound license. Contributions use
  the Developer Certificate of Origin (see `CONTRIBUTING.md`).
- "No license may get in the way" means no field-of-use, CLA-relicense, or
  patent-kill dependency terms — not a rejection of copyleft on our own code.

## Stack

A Rust Cargo workspace. There is **no Tokio and no async runtime**.
Concurrency is `std::thread`, `std::net` TCP/UDP, and `crossbeam-channel`.

Crates, from the bottom up (each builds only on those above it):

| Crate | Holds | Needs |
|---|---|---|
| `freespeak-proto` | Identity and keys, the encrypted channel, SFrame, frames and every wire message, roles, nodes, members, bot models, transfers | No sockets, threads, audio, images or windows |
| `freespeak-opus`, `freespeak-art` | Vendored Opus, sticker art | C sources built by `cc` |
| `freespeak-lua` | The Lua sandbox for widgets, host bots and people's themes | RemedyLua (Lua 5.4 in safe Rust, no C) |
| `freespeak-audio` | Sound devices (feature `devices`, cpal), noise suppression, echo cancellation, voice activity, jitter buffer | Without `devices`, voice runs on the null backend and no sound library is needed |
| `freespeak-store` | Files on disk: the logging setup, the host's message store and its search index, the bot audit log | `freespeak-proto` only |
| `freespeak-hostbots` | The host bot engine (recipes, rules, Lua scripts) and bots' guarded web access | `freespeak-proto`, `freespeak-lua`; curl for web requests |
| `freespeak-core` | Networking, the host, the client, voice engine, media, updates. Re-exports the modules of the crates above under their old paths | `devices` (default) passes through to `freespeak-audio` |
| `freespeak-server` | The headless host and relay (`freespeak-server`, and the app's `freespeak host` / `freespeak relay`) | `freespeak-core` without `devices`: no window, GPU or sound library (checked in CI) |
| `freespeak-bot`, `freespeak-video`, `freespeak-cli` | The bot SDK, screen capture, the desktop app | The app takes `devices` |

Splitting `freespeak-core` further (host and client apart, media apart) is
planned; the re-exports keep paths stable while it happens. What holds the
host and client together today is that the host is also its owner's own
member: the host core runs that member's voice and hub events (`voice`,
`space`) and the client reads the host's message types (`ChatMessage`,
`FileMessage`). Pulling them apart means first moving those shared types
into a crate both build on, then giving the host's own member an ordinary
client connection to itself.

Default is to write it ourselves. Outside code is limited to things where a
mistake would silently break security or voice quality.

### Irreducible dependencies (and why we do not write them)

| Dependency | Why writing it ourselves would be worse |
|---|---|
| Rust standard library and compiler (MSRV 1.91) | A compiler, allocator, and OS bindings are not the product. |
| OS APIs (sockets, files, audio devices later, process model) | These *are* the computer. We call them. |
| `openmls` 0.9.2 plus `openmls_rust_crypto` 0.6.0, `openmls_basic_credential` 0.6.0, and `openmls_traits` 0.6.0 | MLS is the group key-agreement protocol (RFC 9420). We vendor and pin a post-audit implementation rather than inventing group AKE. The May 2026 SRLabs audit covered the 0.7.3 / 0.8.1 line; 0.9.2 is the current crate in that lineage. MIT; vendored sources cannot be relicensed out from under us. If this crate ever becomes a problem, the replacement is an in-house MLS layer on the same primitives — not a homemade primitive suite. |
| RustCrypto primitives pulled in by that provider (AES-GCM, ChaCha20-Poly1305, HKDF, SHA-2, Ed25519, HPKE) | **Hand-rolling crypto primitives is the change most likely to hurt security.** We use the RustCrypto-based OpenMLS provider (not libcrux, not a custom backend) and pin it. |
| Official `libopus` 1.5.2, compiled from vendored C by the `cc` crate through a thin in-house crate (`freespeak-opus`) | A homemade speech codec will sound worse and steps into a patent thicket. We vendor the official BSD-3-Clause sources (portable float API only; no DNN models, no asm) and bind them ourselves rather than taking a third-party Rust Opus crate, so there is no extra CLA or crates.io binding maintainer in the trust path. Builds stay offline-reproducible. |
| `cpal` 0.18.2 | Talking to WASAPI (Windows) and ALSA (Linux) is OS-facing I/O. We would still call the same APIs. Default hosts only; no ASIO/JACK. |
| `ringbuf` 0.6.0 | Pre-allocated SPSC ring so the audio callback never allocates. Small and widely used. |
| OS HTML/CSS engine (later, for Host Space preview) | Writing a browser is years of work and would still be a vulnerability magnet. Step 1 only writes a Host Space directory to disk. |
| Lua 5.4 on RemedyLua (safe Rust, MIT OR Apache-2.0), through the in-house `freespeak-lua` crate | Custom Home widgets, host bots and people's themes run code written by strangers. RemedyLua is Lua 5.4 in safe Rust with no `unsafe`, checked result for result against the reference C Lua 5.4.7 (vendored in `third_party/lua` as that test oracle only, never shipped). The sandbox (text-only loading, reduced libraries, exact instruction, memory and time limits, the host's interrupt) is ours, in `freespeak-lua`. |
| `crossbeam-channel` 0.5.17 | Small, widely reviewed MPMC channels. Replacing it with ad-hoc queues is not a privacy win. |

The GUI is RemedyUI. It draws with the GPU through wgpu (Direct3D 12, Vulkan or Metal) and falls back to its own CPU renderer. Screen readers work through AccessKit.

The audio callback (cpal) only writes into a pre-allocated `ringbuf`. A worker
thread encodes with libopus, seals each frame with the speaker's own SFrame
key, and sends it over UDP, falling back to length-prefixed TCP. The host
forwards ciphertext. Receivers jitter-buffer, decode, mix locally, and apply
per-speaker volume. Each speaker's key is random and is sealed (HPKE) to each
person in its voice node only, carried in MLS messages; a new key is made
whenever someone leaves the node (`voice_keys.rs`). CI uses `FREESPEAK_AUDIO=null` (or a synthetic backend)
when no device is present; Linux CI still installs `libasound2-dev` so cpal
links.

The connection between a device and the host is encrypted too. The host's
greeting is signed with its identity key and carries a key made for that
connection; the device checks the signature against the key in its invite,
seals a fresh secret to the connection key, and from then on every frame in
both directions is sealed with ChaCha20-Poly1305 under keys derived from that
secret (`channel.rs`). Group messages inside it are still end-to-end
encrypted with MLS, so the host reads only what it needs to route them.

Everything else is in-house: invites, admission, the wire header, the append-only
log, CRC-32, atomic MLS snapshots, the thin ciphertext forwarder, the CLI, and
the license checker.

Rejected: LiveKit, Matrix/Synapse, libwebrtc, vendor STUN/TURN clouds, anything
with a CLA, open-core gating, BSL/BUSL, Commons Clause, field-of-use terms, or
telemetry.

### Smallest safe crypto base

- Primitives: the RustCrypto suite behind `openmls_rust_crypto`, vendored and
  pinned. Cargo.lock is committed. `cargo vendor` is committed so builds never
  need crates.io.
- Protocol layer: OpenMLS, vendored and pinned, for group key agreement and
  application-message AEAD. SFrame keys are **per sender** and random, and a
  speaker seals its key with HPKE (RFC 9180, from the same crypto provider)
  to each person in its voice node — never a homemade KDF. (See RFC 9605 §5.2
  and §7.2: a shared SFrame key would let any member impersonate any other.)
  Nobody outside the node can work a key out, and the copies travel in MLS
  messages, so the group vouches for who handed out which key.
- We may later replace OpenMLS with an in-house MLS implementation on the same
  primitives. We will not hand-roll AES, nonces, Ed25519, HKDF, or a codec.

## Storage

- Chat and membership events: a flat append-only log, length-prefixed, with a
  per-record CRC-32 (ISO 3309 / ZIP polynomial, implemented in-house). On load,
  the file is truncated at the first torn or corrupt record. Earlier intact
  records are kept.
- MLS state: a separate file, a snapshot of OpenMLS `MemoryStorage`, written
  atomically (write temp, `fsync`, rename). OpenMLS deletes old epoch secrets
  from that store as the epoch advances; we never write them back, and they
  are never reused.

## Transport and anonymity

- One wire header for UDP and TCP, documented in `wire-format.md`. Over TCP,
  frames are length-prefixed. Voice frames older than 150 ms are skipped at
  the reader. Replay protection is a sequence window per sender and epoch.
- Voice travels UDP by default. The first authenticated datagram binds a
  source address to a leaf. Members without a UDP association receive the
  same ciphertext over TCP (needed later for optional Tor, which is TCP-only).
- Control and a media fallback must keep working over TCP so optional Tor or a
  self-hosted TCP relay can be added later. Tor carries TCP streams, not raw
  UDP. Onion routing is not the default in this step.
- Metadata minimization: no global participant identifier, no telemetry, no
  crash phone-home. The host stores ciphertext, admission state, and what it
  needs to operate. The host necessarily sees client IP addresses; we do not
  log them by default, and we do not pretend the host is identity-blind.

## Costly-to-retrofit security (already in this step)

- Admission is not decryption.
- Only the host/admin device Commits on a private host.
- No silent plaintext fallback: if MLS encryption or membership fails, the
  message is not sent in the clear.
- Per-sender media keys from the MLS exporter (implemented and tested, used
  for voice in step 2).
- User-visible fingerprints and a group safety number. Nicknames are labels.
- History is not given to new members automatically. A Welcome starts a new
  member at the current epoch.

## Step 1 out of scope (deferred)

Full Host Space isolation in a webview, federation, bridges,
mobile, browser-only clients, video, spatial audio, onion routing as a
default, post-quantum ciphersuites, and a formal third-party audit.
