# FreeSpeak

**Accountless, self-hosted chat and voice. Encrypted on every connection; voice and screen shares end to end.**

**Status: v0.3.0, private repository.** What changed: [CHANGELOG.md](CHANGELOG.md). It has had an internal red-team pass
([docs/security-review.md](docs/security-review.md)) but no independent
audit. It is not ready for real secrets or real adversaries.

![A hub in FreeSpeak: text and voice nodes, the voice ring, emoji, reactions and a sticker](docs/screenshots/space.png)

FreeSpeak is a chat and voice program you run yourself. A host on your own
machine creates a hub and issues a signed invite. Clients generate device
keys locally, join by invite, and talk over an encrypted connection to the
host (ChaCha20-Poly1305, opened to the key in the host's signed greeting).
The host passes each message on to the members allowed to see its node; as
the hub's owner it can read them, and says so. Voice frames are encrypted
end to end with per-sender SFrame keys that each speaker hands, sealed and
signed, only to the people in its voice node: the host forwards them and
cannot listen unless it sits in the node itself. Peers do not learn one
another's IP addresses. One host can serve tens of thousands of members
([docs/design/large-spaces.md](docs/design/large-spaces.md)).

There is no official service, no accounts, no telemetry, and no kill switch.

| Home | Direct messages |
| --- | --- |
| ![Home: friends, hubs you host and hubs you joined](docs/screenshots/home.png) | ![A one-to-one friend conversation](docs/screenshots/friend-dm.png) |
| **Screen sharing** | **Emoji and stickers** |
| ![Watching a shared screen, with the share panel](docs/screenshots/screen-share.png) | ![The emoji and sticker picker](docs/screenshots/emoji-picker.png) |
| **Skins and fonts** | **Nodes, roles and permissions** |
| ![Settings → Appearance with the built-in skins](docs/screenshots/skins.png) | ![Settings → Host: host type, attachment limit, nodes and roles](docs/screenshots/host-roles.png) |

## Platforms

| Platform | Package | Notes |
| --- | --- | --- |
| Windows | `FreeSpeakSetup.exe` | Signed one-click installer: shortcuts, uninstaller, firewall rules for TCP/UDP 7420. |
| Linux | AppImage and `.deb` | Built by `pack/linux/build.sh`. Needs ALSA. Screen sharing needs GStreamer, and on Wayland also PipeWire and xdg-desktop-portal. |
| Android | APK | AAudio voice and a native `libfreespeak.so`. See [docs/android.md](docs/android.md). |
| macOS | Universal `.dmg` | Built in CI, ad-hoc signed and not notarized yet. See [docs/macos-signing.md](docs/macos-signing.md). |

## Features

### Hubs, chat and friends
- **No accounts.** Device keys are made on the device. A hub is joined with
  a signed, revocable `freespeak-invite:` string; the host fingerprint and a
  group safety number are shown for out-of-band checks.
- **Host types.** A host runs as `chat`, `speak` (voice) or `combined`, and
  can add a **game** file area that publishes versioned mods, maps and
  configs for members to download.
- **Nodes and roles.** A hub holds text and voice nodes. The host decides
  whether members may add or edit nodes, sets what each role (Owner, Admin
  and your own) may do, and can hide or open a node per role.
- **Friends and DMs.** Add a friend with a one-time `freespeak-friend:`
  invite and talk one-to-one in a hub of your own two, hosted on one of
  your computers, so only the two of you can read it.
- **Display names and avatars.** A local adjective-plus-noun name (for
  example `Sleepy Walrus`) you can reroll until you type your own, and an
  identicon from your key. A custom PNG, JPEG or WebP is cropped, stripped
  of EXIF and re-encoded on the device before it is sent.
- **Attachments.** Chunked, resumable transfers, each piece sealed with
  AES-128-GCM under a random key the sender puts in the manifest, plus a
  manifest SHA-256, inside the encrypted connection. The host
  sets a size limit, 100 MiB by default or unlimited. Optional local ClamAV
  scanning is off by default and never uploads a file or a hash
  ([docs/scanning.md](docs/scanning.md)).
- **Pictures, GIFs and links.** Images and GIFs render in the thread. GIFs
  come from a local library (with thumbnails, search and stars) and the
  host's curated pack; online GIPHY search is opt-in, needs your own key and
  the host's permission, and receivers never contact GIPHY
  ([docs/gifs.md](docs/gifs.md)). Link previews are off by default.
- **Emoji and stickers of our own.** Every glyph is original art drawn by
  the app (`crates/freespeak-art`), with search, recents, skin tones,
  `:name` completion, reactions and sticker packs. A sticker travels as its
  art source, so no image decoder runs on it ([docs/emoji.md](docs/emoji.md)).
- **Edit, delete and reply.** Hover a message to reply, copy, edit or delete
  it. Edits are marked, deletes ask for a second click, and the Up arrow
  edits your last message.
- **Formatting.** `**bold**`, `*italics*`, `~~strike~~`, `` `code` `` and
  `||spoilers||`, which can be turned off.
- **Sounds and notifications.** Chimes made by the app for mentions,
  messages and voice-node arrivals, each with its own switch. Desktop
  notifications name the sender, never the text.
- **Storage.** Messages go in an append-only log with a per-record CRC-32;
  torn or corrupt tails are truncated on load.
- **Backup.** Move your identity to a new computer with an `.fsbackup` file,
  encrypted with AES-256-GCM using a key derived from your passphrase with
  PBKDF2-SHA256.

### Voice and screen
- Opus voice over UDP with a TCP fallback. Push-to-talk, voice activation or
  open mic, mute/deafen with keybinds, a mic test that tells you whether it
  heard you, device selection, per-speaker volume and speaking indicators.
- When someone leaves a voice node the remaining speakers re-key, so a member
  who left or was removed cannot decode new frames.
- **Screen sharing (Windows and Linux):** share a display with your voice node or one
  member. It is encoded on the GPU you pick, encrypted on your device, and
  relayed by a host that cannot see it. Shares you watch are decoded on the
  graphics card, with the processor as a fallback
  ([docs/screen-share.md](docs/screen-share.md)).

### Reach
- A hub opening asks the router for a port (UPnP or NAT-PMP) and puts its
  public, IPv6 and local addresses in the invite; members try them side by
  side.
- Where no router helps (mobile networks, CGNAT, closed firewalls) anyone
  can run `freespeak relay`. Host and members connect out to it, and it
  passes along traffic it cannot read or forge
  ([docs/networking.md](docs/networking.md)).

### Bots
- Bots are members of the hub like people, on the same encrypted connection.
  There is no central bot server and no plaintext side channel to the host,
  and a bot gets only the scopes the host ticks.
- Libraries: Rust (`crates/freespeak-bot`), Python
  (`python/freespeak_bot.py`) and JavaScript (`javascript/freespeak_bot.js`),
  with welcome, poll, moderation and music examples. See
  [docs/bot-api.md](docs/bot-api.md) and
  [docs/bot-threat-model.md](docs/bot-threat-model.md).

### Look, language and accessibility
- **Guided setup and a built-in guide.** First run walks through language,
  name, look, microphone and your first hub. **F1** opens 18 pages of
  searchable help, the same as [docs/wiki](docs/wiki/README.md).
- **Graphics.** Settings → Graphics shows what draws the window, and lets you
  choose graphics card, software or automatic, vertical sync, a frame-rate
  limit and hardware video decoding.
- **Interface size** from 80% to 150% (Ctrl + / − / 0).
- **Settings** has General, Voice, Chat, Appearance, Graphics, Host (when you run a
  hub) and About tabs, each with a Simple and an Advanced view. Every user
  and host setting is visible; crypto safety invariants are shown read-only
  with an explanation.
- **Skins.** Thirteen built-in skins, Dark Forest by default, including
  Deutan, Protan and Tritan palettes for color-vision differences, all
  contrast-tested. Add `.fskin` files, or edit one live with a preview
  ([docs/skins.md](docs/skins.md)).
- **Fonts.** Remedy Sans UI by default, FreeSpeak's own Remedy Sans,
  AhmiPrint and Ahmi Pixel, plus Inter, Atkinson Hyperlegible, OpenDyslexic
  and JetBrains Mono. Text is
  snapped to the pixel grid by default (Settings → Appearance → Sharp text).
- **Reduce motion** pauses animations; GIFs also pause when the window is
  not focused.
- **Languages.** English, Español, 简体中文, हिन्दी, العربية, Français,
  Português (Brasil), Русский, 日本語, Deutsch and বাংলা ship; adding one is a
  single `.flang` file ([docs/languages.md](docs/languages.md)).

## Getting started (Windows)

1. Install `FreeSpeakSetup.exe` and open FreeSpeak from the Start Menu. A
   short setup asks for your language, a name, a look and your microphone,
   then offers to host or join. Press **F1** any time for the guide.
2. **Host a hub**, then share the `freespeak-invite:` string out of band.
   A friend uses **Join with invite**, pastes it, and confirms the host
   fingerprint. Reopen a hub later from its Home card.
3. **Add friend** makes a one-time `freespeak-friend:` invite. After they
   accept, open the DM from Friends and compare safety numbers out of band.

**Compare fingerprints in person or over a channel you already trust.** A
nickname is only a label.

### Updates

Settings → About → Check for updates. Releases carry a signed update
manifest, and the Windows updater pins the FreeSpeak Authenticode
certificate in `pack/FreeSpeak.cer`. Because the repository is private, use
**Open releases page** to fetch a newer installer yourself, or paste a token
or update URL under About → Advanced (stored encrypted on this device).
Linux, macOS, Android and source builds are covered in
[docs/updates.md](docs/updates.md).

## Build

Requires Rust 1.91 or later. On Linux, install ALSA headers
(`libasound2-dev`). Dependencies are vendored in `vendor/`, so builds do not
need crates.io. Official libopus 1.5.2 C sources in `third_party/opus` are
compiled by the `cc` crate.

The interface depends on [RemedyUI](https://github.com/AhmiDarrow/RemedyUI).
From the FreeSpeak checkout, clone RemedyUI beside it and check out the pinned
revision.

```bash
git clone https://github.com/AhmiDarrow/RemedyUI.git ../RemedyUI
git -C ../RemedyUI checkout --detach "$(cat REMEDYUI_REV)"
cargo build --release --offline --locked
```

The binary is `target/release/freespeak` (`freespeak.exe` on Windows). Run
the tests the same way; `FREESPEAK_AUDIO=null` makes a missing sound card
fine:

```bash
FREESPEAK_AUDIO=null cargo test --offline --locked --workspace
```

Packages are built by the scripts in `pack/` (see [pack/README.md](pack/README.md))
and by these workflows in `.github/workflows/`:

| Workflow | What it does |
| --- | --- |
| `ci.yml` | Offline build, tests, clippy and an OSI license check |
| `windows-installer.yml` | Signed `FreeSpeakSetup.exe` (Inno Setup) |
| `linux-package.yml` | AppImage and `.deb`, on release tags |
| `macos-package.yml` | Universal `.dmg` |
| `android-package.yml` | APK, on release tags |
| `sign-release-manifest.yml` | Signs a release's update manifest |
| `four-platform-room.yml` | End-to-end node across host, Linux and Android |

## Command line

`freespeak` with no arguments, or `freespeak gui`, opens the desktop window.
Its data directory is `%LOCALAPPDATA%\FreeSpeak` on Windows,
`~/Library/Application Support/FreeSpeak` on macOS, and
`$XDG_DATA_HOME/freespeak` (by default `~/.local/share/freespeak`) on Linux.
The commands below (`host`, `join`, `chat`, `voice`, `bot`) use
`./freespeak-data` in the current folder instead. `--data DIR` overrides
either, and so does the `FREESPEAK_DATA` variable for the window.

```text
freespeak host  [--bind ADDR] [--advertise ADDR] [--node chat|speak|combined]
                [--invite-out FILE] [--relay HOST:PORT] [--no-router]
freespeak join  <invite|file> [--name PSEUDONYM]
freespeak chat
freespeak voice [--mode ptt|vad|open] [--mic NAME] [--speaker NAME] [--tcp] [--mute] [--deafen]
freespeak voice --list-devices | --mic-test
freespeak relay [--bind 0.0.0.0:7430] (--allow FINGERPRINT[,..] | --allow-file FILE | --open) [--public IP:PORT]
freespeak bot   [--invite TOKEN] [--name NAME] [--listen 127.0.0.1:7421]
freespeak --version | --check-update | --apply-update
```

`freespeak --help` lists the rest, including the smoke tests and the update
signing tools.

### Two PCs on a LAN

On the host PC (say `192.168.1.20`), open TCP *and* UDP port 7420, then:

```bash
./target/release/freespeak host --data ./host-data --bind 0.0.0.0:7420 --advertise 192.168.1.20:7420 --node combined
```

It prints a host fingerprint, a group safety number and an invite string
(also written to `./host-data/invite.txt`). Leave it running. On each
client, with its own `--data` directory:

```bash
./target/release/freespeak join --data ./alice-data "freespeak-invite:..."
```

```bash
./target/release/freespeak voice --data ./alice-data --mode vad
```

In a voice session: `/mute` `/unmute` `/deafen` `/undeafen` `/talk` `/stop`
`/mode ptt|vad|open` `/vol <leaf> <gain>` `/members` `/quit`. On Windows in
PTT mode, hold Space to speak.

### Through a relay

```bash
./target/release/freespeak relay --allow <the host's fingerprint>
```

```bash
./target/release/freespeak host --relay relay.example.org:7430
```

## Opus binding

libopus is the speech codec. We vendor the official 1.5.2 C sources
(BSD-3-Clause) and compile them through a thin in-house FFI
(`crates/freespeak-opus`). A third-party binding would add another
maintainer and possibly a CLA to the trust path, and would be harder to keep
offline-reproducible.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/freespeak-proto` | The shared language, with no I/O: identity and keys, the encrypted channel, wire messages, roles, nodes, members, bot models, transfers |
| `crates/freespeak-core` | The running host and client: networking, voice, scanning, updates, backups |
| `crates/freespeak-store` | Files on disk: the append-only log, the host's message store and search index, the bot audit log |
| `crates/freespeak-audio` | Sound devices, noise suppression, echo cancellation, voice activity, jitter buffer |
| `crates/freespeak-ui` | The interface on RemedyUI: screens, widgets, skins, languages |
| `crates/freespeak-cli` | The `freespeak` binary: the command line, and the desktop and Android window |
| `crates/freespeak-server` | Hosting a hub, or running a relay, on a machine with no screen |
| `crates/freespeak-hostbots` | Bots that run inside the host (recipes, rules, Lua) and their guarded web access |
| `crates/freespeak-lua` | The Lua 5.4 sandbox for custom widgets, host bots and themes |
| `crates/freespeak-opus` | In-house libopus FFI |
| `crates/freespeak-video` | Screen capture, GPU encode and decode |
| `crates/freespeak-art` | Original emoji and sticker art, and its vector format |
| `crates/freespeak-bot` | Rust bot library and the localhost bot API |
| `crates/license-check` | Fails the build on a non-OSI dependency license |
| `python/`, `javascript/` | Bot libraries and examples |
| `skins/`, `lang/` | Built-in skins and translations |
| `pack/` | Installers, packaging and CI scripts |

## Documentation

- [docs/wiki](docs/wiki/README.md) — the user guide, also built into the app (F1)
- [CHANGELOG.md](CHANGELOG.md) — what changed in each version
- [docs/architecture.md](docs/architecture.md) — locked design decisions, stack, and irreducible dependencies
- [docs/wire-format.md](docs/wire-format.md) — on-the-wire frames, voice payloads, and invite tokens
- [docs/networking.md](docs/networking.md) — reaching a hub from anywhere, and relays
- [docs/security-review.md](docs/security-review.md) — November 2026 red-team review: found, fixed, still open
- [docs/bot-api.md](docs/bot-api.md) and [docs/bot-threat-model.md](docs/bot-threat-model.md) — bots
- [docs/screen-share.md](docs/screen-share.md) — screen sharing, what is and is not built
- [docs/gifs.md](docs/gifs.md) — local GIF library and opt-in GIPHY search
- [docs/emoji.md](docs/emoji.md) — emoji and sticker format
- [docs/skins.md](docs/skins.md) — skin format, built-in skins, and an [example](docs/examples/ocean.fskin)
- [docs/languages.md](docs/languages.md) — using FreeSpeak in another language, and adding one
- [docs/scanning.md](docs/scanning.md) — optional local ClamAV scanning of attachments
- [docs/updates.md](docs/updates.md) — signed installers and in-app updates
- [docs/android.md](docs/android.md) — Android client
- [docs/macos-signing.md](docs/macos-signing.md) — macOS signing and notarization
- [THIRD_PARTY.md](THIRD_PARTY.md) — bundled third-party code and licenses

## License

FreeSpeak code is licensed under AGPL-3.0-or-later. Bundled dependencies,
fonts, and fixtures carry their respective licenses and notices, listed in
[THIRD_PARTY.md](THIRD_PARTY.md). See [CONTRIBUTING.md](CONTRIBUTING.md) for
the Developer Certificate of Origin.
Protocol notes under `docs/` are meant to let independent implementations
use the wire format without taking the reference code.
