<div align="center">

<img src="branding/icon/freespeak-icon-256.png" alt="" width="96" height="96">

# FreeSpeak

**Self-hosted voice, chat, and screen sharing for the people you invite.**

[![Powered by RemedyUI](https://img.shields.io/badge/Powered%20by-RemedyUI-22c7b8?style=for-the-badge)](https://github.com/AhmiDarrow/RemedyUI) [![License](https://img.shields.io/badge/License-AGPL--3.0--or--later-fdb85b?style=for-the-badge)](LICENSE) [![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-f06a52?style=for-the-badge&logo=rust)](Cargo.toml)

[**Download FreeSpeak**](https://github.com/AhmiDarrow/FreeSpeak/releases/latest) · [Theme gallery](docs/theme-gallery.md) · [Get started](#get-started) · [Documentation](#documentation)

</div>

![FreeSpeak in the Traditional theme with voice rooms and chat](docs/screenshots/showcase/themes/traditional.webp)

## Run a hub on your own machine

Create a hub, invite your group, and start talking. FreeSpeak makes device keys locally and uses signed invites. There are no accounts, no telemetry, and no central FreeSpeak service to sign into. You can host chat, voice, or both, with an optional file area for mods, maps, and configs.

| Connect | Organize | Share |
| --- | --- | --- |
| Opus voice, push-to-talk, per-speaker volume, and friend DMs | Text and voice nodes, roles, a quick switcher, and a catch-up view | End-to-end encrypted screen sharing on Windows and Linux, plus resumable attachments |

## Make the hub yours

**Fourteen built-in themes** change the whole layout of a hub, including how you navigate rooms, see who is talking, and reach controls. Start with Traditional or try Clean, Metro, Notebook, Arcade, and others. [Explore the theme system](docs/themes.md).

| Treehouse | Tabletop |
| --- | --- |
| [![Treehouse theme](docs/screenshots/showcase/themes/treehouse.webp)](docs/screenshots/showcase/themes/treehouse.webp) | [![Tabletop theme](docs/screenshots/showcase/themes/tabletop.webp)](docs/screenshots/showcase/themes/tabletop.webp) |

| Terrarium | Constellation |
| --- | --- |
| [![Terrarium theme](docs/screenshots/showcase/themes/terrarium.webp)](docs/screenshots/showcase/themes/terrarium.webp) | [![Constellation theme](docs/screenshots/showcase/themes/constellation.webp)](docs/screenshots/showcase/themes/constellation.webp) |

[See all fourteen themes](docs/theme-gallery.md).

**Home widgets** give a hub a shared landing page. Browse 30 bundled RemedyLua starters for community hubs, streaming, roleplay, and utilities. Each widget has its own settings. [Read the widget guide](docs/widgets.md).

| Widget library | Hub Home |
| --- | --- |
| ![The RemedyLua library with previews and filters](docs/screenshots/showcase/widget-library.webp) | ![A populated Home board with configurable RemedyLua widgets](docs/screenshots/showcase/widget-board.webp) |

[See the widget configuration panel](docs/screenshots/showcase/widget-configuration.webp).

**Bots** join your hub as members with the scopes you grant them. Build welcome bots, polls, moderation tools, and more with Rust, Python, or JavaScript. [Read the bot API](docs/bot-api.md).

| Screen sharing | Chat and original emoji |
| --- | --- |
| ![FreeSpeak screen sharing controls alongside a chat](docs/screenshots/showcase/screen-sharing.webp) | ![The emoji picker beside a chat in FreeSpeak](docs/screenshots/showcase/chat-and-emoji.webp) |

## Privacy and security

Voice and screen shares use end-to-end encryption. Hub text visibility follows the hub’s reader and bot policy. The app shows when the host can read a node. Check fingerprints over a channel you already trust, and read the [security review](docs/security-review.md) before relying on FreeSpeak for sensitive communications.

FreeSpeak has had an internal review and still awaits an independent audit.

## Get started

Get a signed installer from [the latest FreeSpeak release](https://github.com/AhmiDarrow/FreeSpeak/releases/latest). You can also build from source below.

| Platform | Package format |
| --- | --- |
| Windows | `FreeSpeakSetup.exe` |
| Linux | AppImage and `.deb` |
| Android | APK · [Android guide](docs/android.md) |
| macOS | [Build from source](#build-from-source) · [macOS packaging guide](docs/macos-signing.md) |

1. Open FreeSpeak and complete setup.
2. Choose **Host a hub** to create a space, or **Join with an invite** to connect to one.
3. Compare the hub fingerprint with your host, then open a text or voice node.

For connectivity across networks, see [Networking and relays](docs/networking.md). For signed installers and updating, see [Updates](docs/updates.md).

![FreeSpeak 0.5.0 Settings showing the official update controls](docs/screenshots/showcase/updates.webp)

## Build from source

Install Rust 1.96 or later. On Linux, install ALSA development headers (`libasound2-dev` on Debian and Ubuntu). The workspace keeps its Cargo dependencies in `vendor/` for offline builds. From a FreeSpeak checkout, place RemedyUI next to it at the pinned revision.

```bash
git clone https://github.com/AhmiDarrow/RemedyUI.git ../RemedyUI
git -C ../RemedyUI checkout --detach "$(cat REMEDYUI_REV)"
cargo build --release --offline --locked
```

The binary is `target/release/freespeak` or `target/release/freespeak.exe` on Windows. Run `freespeak --help` for server, relay, and diagnostic commands. On Bash, `FREESPEAK_AUDIO=null cargo test --offline --locked` runs the tests with the null audio backend.

## Documentation

- [User guide](docs/wiki/README.md) · [Keyboard shortcuts](docs/wiki/keyboard-shortcuts.md) · [Changelog](CHANGELOG.md)
- [Themes](docs/themes.md) · [Skins](docs/skins.md) · [Languages](docs/languages.md) · [Emoji and stickers](docs/emoji.md)
- [Home widgets](docs/widgets.md) · [Bot API](docs/bot-api.md) · [Bot permissions and security](docs/bot-threat-model.md)
- [Architecture](docs/architecture.md) · [Wire format](docs/wire-format.md) · [Contributing](CONTRIBUTING.md)

## License

FreeSpeak is licensed under [AGPL-3.0-or-later](LICENSE). Bundled components carry their own [third-party licenses and notices](THIRD_PARTY.md).
