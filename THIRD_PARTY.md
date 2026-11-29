# Third-party notices

FreeSpeak itself is licensed under AGPL-3.0-or-later (see `LICENSE`). Rust
crate licenses are reviewed by `cargo deny` and `license-check`. This file
covers bundled or redistributed components that are not those crates.

## Other in-tree third-party trees

- `third_party/lua` — Lua 5.4.7 C library sources from PUC-Rio, MIT
  (`third_party/lua/LICENSE`; provenance and checksum in `FREESPEAK.md`)
- `third_party/opus` — libopus 1.5.2 C sources, BSD-3-Clause
  (`third_party/opus/COPYING`)
- `third_party/fonts` — FreeSpeak's own typefaces by Ahmi Darrow, each under
  the SIL Open Font License 1.1: Remedy Sans
  (`third_party/fonts/OFL-RemedySans.txt`), AhmiPrint
  (`third_party/fonts/OFL-AhmiPrint.txt`) and Ahmi Pixel
  (`third_party/fonts/OFL-AhmiPixel.txt`); sources and versions in
  `third_party/fonts/SOURCE.txt`
- Remedy Sans UI, the default interface font — by Ahmi Darrow, under the SIL
  Open Font License 1.1; it comes with RemedyUI's `remedy-ui-fonts` crate
  (`fonts/OFL-RemedySansUI.txt` there), not from `third_party/fonts`
- `third_party/fonts` — four free fonts a user can choose in Settings →
  Appearance, Regular and Bold each, unchanged from their upstream releases
  and each under the SIL Open Font License 1.1: Inter 4.1 by The Inter
  Project Authors (`OFL-Inter.txt`), Atkinson Hyperlegible by the Braille
  Institute of America (`OFL-AtkinsonHyperlegible.txt`), OpenDyslexic
  0.91.12 by Abbie Gonzalez (`OFL-OpenDyslexic.txt`; Reserved Font Name
  "OpenDyslexic") and JetBrains Mono 2.304 by The JetBrains Mono Project
  Authors (`OFL-JetBrainsMono.txt`); sources, versions and SHA-256 sums in
  `third_party/fonts/SOURCE.txt`

The emoji and stickers in `crates/freespeak-art/art` are original FreeSpeak
art under the project license. No third-party emoji set is bundled.

- `crates/freespeak-audio/src/testdata/librispeech_2830_1s_48k.raw` — 1-second
  excerpt from LibriSpeech test-clean, speaker 2830 (OpenSLR 12, CC BY 4.0),
  used only as a noise-suppression unit-test fixture.
  <https://www.openslr.org/12>

## Acoustic echo cancellation (sonora-aec3)

Live microphone capture can cancel speaker-to-mic echo with AEC3, a
pure-Rust port of WebRTC's Echo Canceller 3. FreeSpeak vendors
`sonora-aec3` 0.3.0 and its companions `sonora-common-audio`,
`sonora-fft`, and `sonora-simd` (all BSD-3-Clause) under `vendor/`.
AEC is default-on for live mics and can be turned off in Settings.
The inject and synthetic quality-test path does not run AEC, so
harness measurements are unchanged.

- Upstream: <https://github.com/dignifiedquire/sonora>
- License text: `vendor/sonora-common-audio-0.3.0/LICENSE` (and the
  matching files in `sonora-fft` and `sonora-simd`). The `sonora-aec3`
  crate declares BSD-3-Clause in its Cargo.toml and README.

## Crypto and font crates FreeSpeak maintains

These replace their crates.io copies through `[patch.crates-io]` so that no
dependency with an open advisory is built or locked. `third_party/README.md`
lists every change.

- `third_party/hpke-rs` (hpke-rs 0.7.0) and `third_party/hpke-rs-rust-crypto`
  (hpke-rs-rust-crypto 0.7.0), Franziskus Kiefer and contributors,
  MPL-2.0. Modified: unused curves, the libcrux backend and the draft
  post-quantum key derivation removed. The modified source is in this
  repository. License text: `third_party/hpke-rs/LICENSE`,
  `third_party/hpke-rs-rust-crypto/LICENSE`.
  Upstream: <https://github.com/celabshq/libcrux>
- `third_party/openmls_rust_crypto` (0.6.0) and
  `third_party/openmls_basic_credential` (0.6.0), Copyright (c) 2020 OpenMLS
  Authors, MIT. Modified: ECDSA and the P-256 cipher suite removed. License
  text: `third_party/openmls_rust_crypto/LICENSE`,
  `third_party/openmls_basic_credential/LICENSE`.
  Upstream: <https://github.com/openmls/openmls>
