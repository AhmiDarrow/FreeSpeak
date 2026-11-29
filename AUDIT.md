# FreeSpeak hardening audit

Scope: `feat/hardening` cut from main `f65b92e0` (v0.2.0). Read-only review of the core protocol, host, transfers, updates, bots, and voice path, plus `README.md`, `docs/`, and the v0.2.0 history in the sibling `FreeSpeak/FINAL.md`. GUI emote and GIF feature code was left to the other worktree except where a shared path join is the same bug as transfers.

Severity is what a hostile peer, or anyone who can open a TCP connection to the host, can do. Local-only files are ranked lower.

The high and medium items below are the defects as found on `f65b92e0`. Each one is fixed on this branch. See "Fixes on this branch".

## High

### H1. Transfer and game file names escape the destination directory

`transfer::validate_name` rejects only empty names, length over 255, `/`, `\`, and NUL. On Windows, `Path::join` replaces the directory when the joined name has a prefix. `C:evil.txt` is such a name and is accepted. `..` and `.` are also accepted. A lexical parent check does not catch `..`, because the parent of `dir/..` is `dir`.

`TransferManager::on_manifest` does `dir.join(&man.name)` after that check. The same join is in `game::file_path`, `game::publish`, and `space::resolve_game_file`. A member can offer a manifest whose name writes outside the transfer directory on every receiver, including the host (the host decrypts application payloads). `:` also opens NTFS alternate data streams (`file.txt:stream`).

Trailing dots and spaces are accepted. Windows strips them on create, so `evil.exe.` can miss an extension block that looks for `.exe`.

### H2. A manifest can claim a tiny size and then write a huge amount

`Manifest::chunk_len` returns the full `chunk_size` for every index that is not the last one. `on_manifest` checks policy against `total_len` only. `chunk_count` is not required to equal `ceil(total_len / chunk_size)`. A member can set `total_len` to 1, `chunk_size` to 256 KiB, and `chunk_count` to a very large number. Each stored chunk writes `chunk_size` bytes. `assemble` loops `0..chunk_count`. The last-chunk subtraction `total_len - chunk_size * (chunk_count - 1)` underflows when the plan is inconsistent.

The sender-side `plan_manifest` is consistent. Decode and `on_manifest` are not. The host forwards ciphertext, so the lie is applied on every member after decrypt. Default policy is 100 MiB; this bypasses it.

### H3. Unauthenticated TCP connections can exhaust the host

`accept_loop` has no connection cap. Each accept spawns `host-conn-tx` and `host-conn-rx`. Accepted sockets have no read timeout. `read_tcp_frame` allocates `vec![0u8; len]` for any length from 30 to 30 + 8 MiB before the peer is authenticated. A client that connects and stalls occupies two threads until the process exits. Enough clients allocating multi-megabyte frames will abort the host on memory.

The idle accept loop already sleeps 250 ms on `WouldBlock`. The core idle wait is 500 ms. This finding is about caps, not a spin.

Authenticated members still need the 8 MiB application cap (`MAX_PAYLOAD`). Shrinking that global cap would break v0.2.0 peers and the single-message file limit (`MAX_PAYLOAD - 256`).

### H4. Wire list counts reserve memory before the bytes exist

These decoders call `Vec::with_capacity(n)` on an attacker-chosen `u32` and only then walk the buffer:

- `protocol::decode_members` (JoinAccept / AuthOk member lists)
- room-state room, occupancy, private, and reorder lists in `decode_app_payload`
- `RoleState::decode_body` (roles, assignments, overrides, ban/mute/bot lists, bot scopes)

A count of `u32::MAX` inside an 8 MiB frame can abort the process before the loop notices the buffer is short. Bot payload decoders already refuse counts above a fixed maximum before they reserve. These paths do not.

`storage::decode_map` reserves `count` and then length-checks each element. That file is local, so it is medium (M2), not this item.

### H5. SFrame counter restarts at 1 for the same epoch key

AES-128-GCM nonces are the left-padded SFrame counter (`voice.rs` seals with `sframe_ctr`, then increments). The worker starts at 1. `VoiceCmd::Keys` sets the counter back to 1 whenever keys are pushed, including when the epoch and the sender key did not change.

The key is `MLS-Exporter("FreeSpeak-SFrame", leaf)`. It is stable for an epoch. Reconnect and a second voice start in the same epoch (app restart, or a duplicate key push) seal again with counter 1 under that key. AES-GCM nonce reuse lets an observer who sees both ciphertexts recover the keystream and forge media. Membership changes bump the epoch, so those resets are safe. Restarts without a new epoch are not.

## Medium

### M1. `load_admitted` panics on a short body

After the CRC check, `load_admitted` indexes `body[pos..pos + 4]` and similar slices with `unwrap`. A file with a matching CRC and a lying count panics the host at startup. The file is local. Bounds-check it and return `Error::storage`.

### M2. MLS snapshot decoder reserves an unbounded map

`storage::decode_map` uses `HashMap::with_capacity(count)` from the file header before the per-entry length checks. Cap the reservation by the remaining bytes.

### M3. Single-message file decode does not re-check the name

`encode_app_file` calls the name check. `decode_app_payload` for `APP_FILE` does not. A member can put `../x` or `C:evil.txt` in ciphertext. The GUI and any later save of that name inherit it. Decode must use the same check as encode.

### M4. Update downloads are not size-capped

`http_plain_get` uses `read_to_end`. `curl_get` keeps the whole body. The installer is then written under the temp directory. The URL is user-configured (or the project release URL). A hostile or compromised URL can make the client buffer an unbounded body. Cap reads and the temp file (512 MiB is enough for the installer) and delete an oversized temp file. Do not weaken Authenticode or the baked manifest key `UPDATE_PUBKEY_HEX`. `FREESPEAK_UPDATE_ALLOW_UNSIGNED` stays a test-only switch.

### M5. Private key files are created with the process umask

`storage::atomic_write` creates `path.tmp`, syncs, and renames. On Unix the mode is whatever the umask leaves. That path writes `identity.bin` (signature key), `mls-state.bin`, invites, and `update-source.bin` (optional GitHub token). Create those files as mode `0600`. The Windows data directory is the user profile; do not change ACLs from this pass.

### M6. Executable-name check misses trailing dots, spaces, and streams

`is_executable_name` trims whitespace and lowercases, then takes the last extension. It does not strip trailing dots, which Windows ignores, and it does not look at the name before an ADS colon. `evil.exe.` and `evil.exe:stream` should still count as executables for the bot file block.

### M7. Replay windows and bot rate buckets are never evicted

`ReplayWindow` grows one entry per `(sender, epoch, channel)`. Application and voice checks run only after the connection has an authenticated leaf and the sender matches that leaf, so an outsider cannot spray keys. Epochs still accumulate for the life of the process. `RateLimiter` buckets are keyed `leaf-{id}` on the host (member-bounded) but the map never drops old keys. Cap both and drop the oldest epoch or the stalest bucket.

## Low / accepted

- Host TCP default `0.0.0.0:7420` is intentional for a self-hosted room. Bot API default is `127.0.0.1:0`.
- Friend pairing listens on `0.0.0.0` for non-loopback advertises so a LAN peer can reconnect. `accept` verifies the invite signature, expiry, and block list before join.
- A bot that has joined the MLS group can decrypt the room until it is kicked. Scopes cannot promise otherwise (`docs/bot-threat-model.md`). Scopes, the mass-mention block, and the host rate limit are enforced in `app_allowed` before fanout. Non-owner `HostPolicy`, `GameIndex`, `RoomState`, and `RoleState` are dropped before fanout.
- `invite::parse_prefixed` reads a local path when the string is not a token and names an existing file. That is the invite-file feature. The contents are parsed as an invite, not sent anywhere by this function.
- UDP voice uses a 4096-byte buffer. A larger datagram fails closed. Opus frames are far smaller.
- `docs/wire-format.md` now matches the reader: lengths below 30 or above 30 + 8,388,608 are rejected, and an unauthenticated host connection rejects above 30 + 262,144. Authenticated frames stay at 8 MiB so v0.2.0 peers keep working.
- Reconnect with backoff exists and is covered by `client_reconnects_after_host_drops_tcp`.
- The audio callback writes a pre-allocated ring buffer (`audio.rs`). SFrame and transfer AEAD reuse one `OpenMlsRustCrypto` per thread instead of building a provider on every seal and open.
- Identity, MLS, and transfer keys go through OpenMLS and RustCrypto. No homemade KDF for SFrame or transfer keys.
- Update signing: non-Windows verifies the ed25519 manifest. Windows verifies the manifest when the baked key is non-zero and still requires Authenticode unless the test override is set. The public key is compiled in. The signing private key is not in the tree.

## Efficiency

- Idle host core waits up to 500 ms (`next_core_wait`). A live voice session or a pending transfer waits 10 ms. Accept sleeps 250 ms when the listener is idle.
- `host_load.rs` is Linux-only (`/proc`). Windows numbers come from `tests/host_load_win.rs` (process CPU and working set; the test thread sleeps during the idle sample). Data dirs are under the temp directory.
- Same debug process-wide harness, `FREESPEAK_AUDIO=null`, 100% means one logical core. Idle: 0.16% CPU and 31.0 MiB before, 0.00% CPU and 12.2 MiB after (working set stayed flat). Four clients, two talkers: 58.64% CPU and 42.2 MiB before, 55.23% CPU and 27.4 MiB after. One sample each. The busy drop lines up with reusing one AEAD provider per thread.

## Dependency advisories

`cargo audit` 0.23.0 (RustSec DB, 2026-11-14) reported three vulnerabilities and two unmaintained warnings. `cargo deny` 0.20.2: advisories failed, bans failed, licenses ok, sources ok. No new crates were added. Parser tests use an in-tree LCG.

They sat under pinned OpenMLS 0.9.2 / RustCrypto and were not fixed by a lockfile bump:

- `crypto-bigint` 0.5.5 (`RUSTSEC-2026-0387`, timing variability, no CVSS). `elliptic-curve` 0.13.8 requires `0.5`. The patched line is `>=0.7.6`.
- `libcrux-kem` 0.0.9 (`RUSTSEC-2026-0331` high 8.7, panic on a short hybrid key; `RUSTSEC-2026-0330` medium 5.6, panic on a short seed). `hpke-rs-libcrux` pins `=0.0.9`.
- Unmaintained, not vulnerabilities: `proc-macro-error2` 2.0.1 (build helper under libcrux). (`ttf-parser` 0.25.1, which egui's fonts used, left with the egui interface.)

**Resolved (fourth review pass).** FreeSpeak now keeps its own copies of `hpke-rs`, `hpke-rs-rust-crypto`, `openmls_rust_crypto` and `openmls_basic_credential` in `third_party/`, with the code for algorithms it does not use taken out: the P-256, P-384 and secp256k1 curves and ECDSA (which brought in `elliptic-curve` and `crypto-bigint`), the libcrux backend (which brought in `libcrux-kem`), and the draft post-quantum key derivation (which brought in `libcrux-sha3` and through it `proc-macro-error2`). FreeSpeak keeps `ttf-parser` itself as well. 64 crates left the lockfile and the vendor tree. `cargo audit` 0.23.0 against the same RustSec database now reports no vulnerabilities and no warnings over 440 crates, and `cargo deny` 0.20.2 passes advisories, bans, licenses and sources. `third_party/README.md` lists every change.
- `cargo deny` bans used to flag the workspace's own path dependencies as wildcards because they had no version. They are now declared once in `[workspace.dependencies]` with a version, and bans passes; duplicate crate versions remain warnings under the existing `deny.toml` policy. Licenses and sources passed.

## Fixes on this branch

H1–H5 and M1–M7 are implemented, with regression tests and an in-tree LCG property test over the parsers (`parsers_reject_hostile_counts_without_panic`). Live host coverage is `tests/hardening.rs` (64-connection cap, then a freed slot, and a pre-auth length that closes the socket before the body is read). No change to the global authenticated `MAX_PAYLOAD`. No GUI emote or GIF editor work. No merge and no release.
