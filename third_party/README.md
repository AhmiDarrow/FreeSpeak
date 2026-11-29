# Third-party code FreeSpeak keeps itself

Each crate here replaces the crates.io copy through `[patch.crates-io]` in the
workspace `Cargo.toml`. FreeSpeak maintains these copies: changes upstream are
not picked up on their own, and a fix upstream has to be brought here by hand.

| Folder | Upstream | License | Why FreeSpeak keeps its own |
| --- | --- | --- | --- |
| `hpke-rs` | hpke-rs 0.7.0 | MPL-2.0 | Removes the libcrux backend and libcrux-sha3. |
| `hpke-rs-rust-crypto` | hpke-rs-rust-crypto 0.7.0 | MPL-2.0 | Removes the P-256, P-384 and secp256k1 KEMs. |
| `openmls_rust_crypto` | openmls_rust_crypto 0.6.0 | MIT | Removes ECDSA and the P-256 cipher suite. |
| `openmls_basic_credential` | openmls_basic_credential 0.6.0 | MIT | Removes ECDSA signing keys. |
| `opus` | libopus 1.5.2 (C) | BSD-3-Clause | Built from source by `freespeak-opus`. |
| `fonts` | FreeSpeak's own and free fonts | OFL and others | See `fonts/SOURCE.txt`. |

## The crypto forks

FreeSpeak's MLS groups use one cipher suite,
`MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519`, and its own sealing uses HPKE
with DHKEM(X25519). Nothing in it uses the NIST curves, secp256k1, ECDSA, the
libcrux backend or the draft post-quantum KEMs. Upstream builds and locks them
all the same, and with them two crates that have open advisories:

- `crypto-bigint` 0.5.5, RUSTSEC-2026-0387 (timing variability in operations
  meant to be constant-time). It came in through `elliptic-curve` 0.13, under
  `p256`, `p384` and `k256`. The fix is in `crypto-bigint` 0.7.6, which
  `elliptic-curve` 0.13 cannot use.
- `libcrux-kem` 0.0.9, RUSTSEC-2026-0330 and RUSTSEC-2026-0331 (panics on a
  short seed or hybrid key). It came in through `hpke-rs`'s optional libcrux
  backend.

The forks remove that code instead of carrying it unused, so neither crate is
built or locked:

- `hpke-rs`: the `libcrux` backend and its features are gone, and so is
  `libcrux-sha3`, used only to derive keys for the draft X-Wing and ML-KEM
  KEMs; deriving those now returns `UnsupportedKemOperation`. That also takes
  out `hax-lib-macros` and the unmaintained `proc-macro-error2`
  (RUSTSEC-2026-0173).
- `hpke-rs-rust-crypto`: the DHKEM(P-256), DHKEM(P-384) and DHKEM(secp256k1)
  arms are gone; those algorithms return `UnknownKemAlgorithm` and
  `supports_kem` accepts DHKEM(X25519) (and the experimental KEMs, as before).
  `rand_core` 0.6, which it took through `p256`, is a direct dependency.
- `openmls_rust_crypto`: ECDSA P-256 and P-384 signing, verifying and key
  generation are gone, and `MLS_128_DHKEMP256_AES128GCM_SHA256_P256` is no
  longer listed as supported; those return `UnsupportedSignatureScheme` or
  `UnsupportedCiphersuite`.
- `openmls_basic_credential`: ECDSA P-256 and P-384 key pairs are gone;
  creating one returns `UnsupportedSignatureScheme`.

Only code for algorithms FreeSpeak does not use was taken out. The X25519,
Ed25519, AES-GCM, ChaCha20-Poly1305 and HKDF code is upstream's, unchanged.
Each change is marked `FreeSpeak fork` in the source.

## Updating

To take a newer upstream release, copy it over the folder, apply the changes
listed above again, and run `cargo audit` and `cargo deny check`. Keep the
license files.
